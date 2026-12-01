use std::{
    env,
    ffi::{c_void, OsStr, OsString},
    fs::File,
    io,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::{Arc, Mutex, OnceLock},
    thread,
    time::Duration,
};

use windows_sys::{
    core::{s, w, HRESULT, PCWSTR},
    Win32::{
        Foundation::{
            ERROR_BROKEN_PIPE, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, HANDLE, WAIT_OBJECT_0,
            WAIT_TIMEOUT,
        },
        Storage::FileSystem::SearchPathW,
        System::{
            Console::{COORD, HPCON},
            JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, JobObjectBasicAccountingInformation,
                JobObjectExtendedLimitInformation, QueryInformationJobObject,
                SetInformationJobObject, TerminateJobObject,
                JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
                JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            },
            LibraryLoader::{GetModuleHandleW, GetProcAddress},
            Pipes::CreatePipe,
            SystemInformation::GetSystemDirectoryW,
            Threading::{
                CreateProcessW, DeleteProcThreadAttributeList, InitializeProcThreadAttributeList,
                ResumeThread, TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject,
                CREATE_SUSPENDED, EXTENDED_STARTUPINFO_PRESENT, INFINITE,
                LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, STARTF_USESTDHANDLES, STARTUPINFOEXW,
            },
        },
    },
};

use super::Size;

pub(super) const MAX_DIMENSION: u32 = i16::MAX as u32;

type RawProc = unsafe extern "system" fn() -> isize;
type CreateConsole = unsafe extern "system" fn(COORD, HANDLE, HANDLE, u32, *mut HPCON) -> HRESULT;
type ResizeConsole = unsafe extern "system" fn(HPCON, COORD) -> HRESULT;
type CloseConsole = unsafe extern "system" fn(HPCON);

struct Api {
    create: CreateConsole,
    resize: ResizeConsole,
    close: CloseConsole,
}

fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| unsafe {
        let kernel = GetModuleHandleW(w!("kernel32.dll"));
        if kernel.is_null() {
            return None;
        }
        Some(Api {
            create: std::mem::transmute::<RawProc, CreateConsole>(GetProcAddress(
                kernel,
                s!("CreatePseudoConsole"),
            )?),
            resize: std::mem::transmute::<RawProc, ResizeConsole>(GetProcAddress(
                kernel,
                s!("ResizePseudoConsole"),
            )?),
            close: std::mem::transmute::<RawProc, CloseConsole>(GetProcAddress(
                kernel,
                s!("ClosePseudoConsole"),
            )?),
        })
    })
    .as_ref()
}

pub(crate) fn supports_terminal() -> bool {
    api().is_some()
}

fn wide(path: &OsStr) -> Vec<u16> {
    path.encode_wide().chain([0]).collect()
}

fn search(name: PCWSTR) -> io::Result<Option<PathBuf>> {
    let mut buffer = vec![0; 260];
    loop {
        let len = unsafe {
            SearchPathW(
                null(),
                name,
                null(),
                buffer.len() as u32,
                buffer.as_mut_ptr(),
                null_mut(),
            )
        } as usize;
        if len == 0 {
            let error = io::Error::last_os_error();
            return match error.raw_os_error().map(|code| code as u32) {
                Some(ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) => Ok(None),
                _ => Err(error),
            };
        }
        if len < buffer.len() {
            return Ok(Some(OsString::from_wide(&buffer[..len]).into()));
        }
        buffer.resize(len, 0);
    }
}

fn find_shell() -> io::Result<PathBuf> {
    if let Some(shell) = search(w!("powershell.exe"))? {
        return Ok(shell);
    }
    // 服务的 PATH 可能不含 Windows PowerShell 的系统目录。
    let mut system = [0; 260];
    let len = unsafe { GetSystemDirectoryW(system.as_mut_ptr(), system.len() as u32) } as usize;
    if len == 0 {
        return Err(io::Error::last_os_error());
    }
    if len >= system.len() {
        return Err(io::Error::other("Windows 系统目录超出路径长度上限"));
    }
    let powershell = PathBuf::from(OsString::from_wide(&system[..len]))
        .join(r"WindowsPowerShell\v1.0\powershell.exe");
    match powershell.metadata() {
        Ok(meta) if meta.is_file() => return Ok(powershell),
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    search(w!("cmd.exe"))?.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "找不到 cmd.exe"))
}

fn check_hresult(status: HRESULT) -> io::Result<()> {
    if status >= 0 {
        Ok(())
    } else if (status as u32 >> 16) & 0x1fff == 7 {
        Err(io::Error::from_raw_os_error(status & 0xffff))
    } else {
        Err(io::Error::other(format!("HRESULT 0x{:08X}", status as u32)))
    }
}

fn dimensions(size: Size) -> COORD {
    COORD {
        X: size.cols.get() as i16,
        Y: size.rows.get() as i16,
    }
}

fn pipe() -> io::Result<(File, File)> {
    let (mut read, mut write) = (null_mut(), null_mut());
    unsafe {
        if CreatePipe(&mut read, &mut write, null(), 0) == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((File::from_raw_handle(read), File::from_raw_handle(write)))
    }
}

struct Console {
    handle: HPCON,
    api: &'static Api,
}

impl Drop for Console {
    fn drop(&mut self) {
        unsafe { (self.api.close)(self.handle) };
    }
}

struct Attributes(Vec<usize>);

impl Attributes {
    fn new(console: HPCON) -> io::Result<Self> {
        let mut size = 0;
        unsafe { InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut size) };
        if size == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut storage = vec![0usize; size.div_ceil(size_of::<usize>())];
        if unsafe {
            InitializeProcThreadAttributeList(storage.as_mut_ptr().cast(), 1, 0, &mut size)
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        let mut attributes = Self(storage);
        if unsafe {
            UpdateProcThreadAttribute(
                attributes.as_ptr(),
                0,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
                console as *const c_void,
                size_of::<HPCON>(),
                null_mut(),
                null(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(attributes)
    }

    fn as_ptr(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.0.as_mut_ptr().cast()
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        unsafe { DeleteProcThreadAttributeList(self.as_ptr()) };
    }
}

fn create_job() -> io::Result<OwnedHandle> {
    let handle = unsafe { CreateJobObjectW(null(), null()) };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    let job = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    if unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(job)
}

fn create_shell(
    shell: &Path,
    directory: &Path,
    console: HPCON,
    job: &OwnedHandle,
) -> io::Result<OwnedHandle> {
    let application = wide(shell.as_os_str());
    let mut command = vec![b'"' as u16];
    command.extend(shell.as_os_str().encode_wide());
    command.extend([b'"' as u16, 0]);
    let directory = wide(directory.as_os_str());
    let mut attributes = Attributes::new(console)?;
    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    // 显式保留空标准句柄，防止系统复制父进程重定向的标准输入和输出。
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.lpAttributeList = attributes.as_ptr();
    let mut info = PROCESS_INFORMATION::default();
    unsafe {
        // 先挂起并分配到 Job，再运行 shell。禁用句柄继承，仅附加伪终端。
        if CreateProcessW(
            application.as_ptr(),
            command.as_mut_ptr(),
            null(),
            null(),
            0,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_SUSPENDED,
            null(),
            directory.as_ptr(),
            &startup.StartupInfo,
            &mut info,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let process = OwnedHandle::from_raw_handle(info.hProcess);
        let thread = OwnedHandle::from_raw_handle(info.hThread);
        if AssignProcessToJobObject(job.as_raw_handle(), process.as_raw_handle()) == 0
            || ResumeThread(thread.as_raw_handle()) == u32::MAX
        {
            let error = io::Error::last_os_error();
            TerminateProcess(process.as_raw_handle(), 1);
            WaitForSingleObject(process.as_raw_handle(), INFINITE);
            return Err(error);
        }
        Ok(process)
    }
}

pub(super) fn start(size: Size) -> io::Result<(Process, File, File, Resizer)> {
    let api = api().expect("终端能力已检查");
    let shell = find_shell()?;
    let executable = env::current_exe()?;
    let directory = executable.parent().expect("节点程序有所在目录");
    let job = create_job()?;
    let (con_input, input) = pipe()?;
    let (output, con_output) = pipe()?;
    let mut handle = 0;
    check_hresult(unsafe {
        (api.create)(
            dimensions(size),
            con_input.as_raw_handle(),
            con_output.as_raw_handle(),
            0,
            &mut handle,
        )
    })?;
    let console = Console { handle, api };
    drop(con_input);
    drop(con_output);
    let process = match create_shell(&shell, directory, handle, &job) {
        Ok(process) => process,
        Err(error) => {
            drop(output);
            return Err(error);
        }
    };
    let console = Arc::new(Mutex::new(Some(console)));
    Ok((
        Process {
            process,
            job,
            console: Arc::clone(&console),
        },
        input,
        output,
        Resizer(console),
    ))
}

pub(super) struct Resizer(Arc<Mutex<Option<Console>>>);

impl Resizer {
    pub(super) fn resize(&self, size: Size) -> io::Result<()> {
        let console = self.0.lock().expect("终端锁未中毒");
        if let Some(console) = console.as_ref() {
            check_hresult(unsafe { (console.api.resize)(console.handle, dimensions(size)) })?;
        }
        Ok(())
    }
}

pub(super) struct Process {
    process: OwnedHandle,
    job: OwnedHandle,
    console: Arc<Mutex<Option<Console>>>,
}

impl Process {
    pub(super) fn exited(&self) -> io::Result<bool> {
        match unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) } {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_TIMEOUT => Ok(false),
            _ => Err(io::Error::last_os_error()),
        }
    }

    pub(super) fn stop(self) -> io::Result<()> {
        let result = self.terminate_job();
        drop(self.job);
        let console = self.console.lock().expect("终端锁未中毒").take();
        drop(console);
        result
    }

    fn terminate_job(&self) -> io::Result<()> {
        let job = self.job.as_raw_handle();
        if unsafe { TerminateJobObject(job, 1) } == 0 {
            return Err(io::Error::last_os_error());
        }
        loop {
            let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
            if unsafe {
                QueryInformationJobObject(
                    job,
                    JobObjectBasicAccountingInformation,
                    (&mut info as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                    size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                    null_mut(),
                )
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
            if info.ActiveProcesses == 0 {
                if unsafe { WaitForSingleObject(self.process.as_raw_handle(), INFINITE) }
                    != WAIT_OBJECT_0
                {
                    return Err(io::Error::last_os_error());
                }
                return Ok(());
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

pub(super) fn output_closed(error: &io::Error) -> bool {
    error.raw_os_error() == Some(ERROR_BROKEN_PIPE as i32)
}
