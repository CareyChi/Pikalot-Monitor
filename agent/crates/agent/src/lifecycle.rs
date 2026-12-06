use std::{
    env,
    ffi::OsString,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use pikalot_protocol::{
    envelope::Payload, Uninstall, UninstallResult, UninstallStatus, UpdateAgent, UpdateResult,
    UpdateStatus,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::{
    sync::{oneshot, Notify},
    time::{sleep, sleep_until, timeout, Instant as TokioInstant},
};

use crate::{auto_update::RELEASE_API, AgentError, Session};

pub const REPO_URL: &str = "https://github.com/CareyChi/Pikalot-Monitor";
pub const AGENT_VERSION: &str = match option_env!("RELEASE_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

#[cfg(target_os = "linux")]
pub const SERVICE_NAME: &str = "pikalot-agent";
#[cfg(windows)]
pub const SERVICE_NAME: &str = "PikalotAgent";

#[cfg(target_os = "linux")]
const BIN_NAME: &str = "pikalot-agent";
#[cfg(windows)]
const BIN_NAME: &str = "pikalot-agent.exe";

const CHECKSUMS_NAME: &str = "SHA256SUMS";
const CHECKSUMS_LIMIT: usize = 1024 * 1024;
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(600);
const HEALTH_WINDOW: Duration = Duration::from_secs(30);
const HEALTH_POLL: Duration = Duration::from_secs(1);
const UNINSTALL_DELAY: Duration = Duration::from_secs(5);
const PENDING_RESULT_POLL: Duration = Duration::from_secs(2);
const PENDING_RESULT_WINDOW: Duration = Duration::from_secs(45);

pub fn version_line() -> String {
    format!("pikalot-agent {AGENT_VERSION}")
}

pub(crate) fn asset_name() -> Result<&'static str, AgentError> {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        Ok("pikalot-agent-linux-amd64.tar.gz")
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    {
        Ok("pikalot-agent-linux-arm64.tar.gz")
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        Ok("pikalot-agent-windows-amd64.zip")
    }
    #[cfg(not(any(
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "aarch64"),
        all(windows, target_arch = "x86_64"),
    )))]
    {
        Err(format!(
            "不支持当前平台架构：{}/{}",
            env::consts::OS,
            env::consts::ARCH
        )
        .into())
    }
}

pub(crate) fn default_install_dir() -> Result<PathBuf, AgentError> {
    #[cfg(target_os = "linux")]
    {
        Ok(PathBuf::from("/opt/pikalot/agent"))
    }
    #[cfg(windows)]
    {
        Ok(
            PathBuf::from(env::var_os("ProgramFiles").ok_or("缺少 ProgramFiles")?)
                .join("Pikalot Agent"),
        )
    }
}

pub(crate) fn default_config_dir() -> Result<PathBuf, AgentError> {
    #[cfg(target_os = "linux")]
    {
        Ok(PathBuf::from("/etc/pikalot"))
    }
    #[cfg(windows)]
    {
        Ok(
            PathBuf::from(env::var_os("ProgramData").ok_or("缺少 ProgramData")?)
                .join("Pikalot Agent"),
        )
    }
}

pub(crate) fn default_target_bin() -> Result<PathBuf, AgentError> {
    Ok(default_install_dir()?.join(BIN_NAME))
}

pub(crate) fn default_result_file() -> Result<PathBuf, AgentError> {
    #[cfg(target_os = "linux")]
    {
        Ok(default_install_dir()?.join("update-result.toml"))
    }
    #[cfg(windows)]
    {
        Ok(default_config_dir()?.join("update-result.toml"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct UpdateResultRecord {
    pub version: String,
    pub status: String,
    pub error: String,
}

impl UpdateResultRecord {
    fn to_proto(&self) -> Result<UpdateResult, AgentError> {
        let status = match self.status.as_str() {
            "succeeded" => UpdateStatus::Succeeded,
            "rolled_back" => UpdateStatus::RolledBack,
            "download_failed" => UpdateStatus::DownloadFailed,
            other => return Err(format!("未知更新结果状态：{other}").into()),
        };
        Ok(UpdateResult {
            version: self.version.clone(),
            status: status as i32,
            error: self.error.clone(),
        })
    }
}

pub(crate) fn write_update_result(
    path: &Path,
    record: &UpdateResultRecord,
) -> Result<(), AgentError> {
    let parent = path.parent().ok_or("更新结果文件路径缺少父目录")?;
    fs::create_dir_all(parent)?;
    let content = toml::to_string(record)?;
    let mut file = tempfile::Builder::new()
        .prefix(".update-result-")
        .tempfile_in(parent)?;
    file.write_all(content.as_bytes())?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|error| error.error)?;
    Ok(())
}

pub(crate) fn read_update_result(path: &Path) -> Result<Option<UpdateResult>, AgentError> {
    let content = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let record: UpdateResultRecord = toml::from_str(&content)?;
    Ok(Some(record.to_proto()?))
}

enum LifecycleState {
    Idle,
    PreparingUpdate,
    ApplyingUpdate(Box<dyn UpdateProcess>, PathBuf),
    UpdateFinished(PathBuf),
    CheckingUpdate,
    PendingUpdateResult(UpdateResult),
    Uninstalling(UninstallAttempt),
}

struct UninstallAttempt {
    process: Option<Box<dyn UpdateProcess>>,
    completions: Vec<oneshot::Receiver<()>>,
}

impl UninstallAttempt {
    fn subscribe(&mut self) -> oneshot::Sender<()> {
        self.completions.retain_mut(|completion| {
            matches!(
                completion.try_recv(),
                Err(oneshot::error::TryRecvError::Empty)
            )
        });
        let (signal, completion) = oneshot::channel();
        self.completions.push(completion);
        signal
    }
}

pub(crate) trait UpdateProcess: Send {
    fn has_exited(&mut self) -> Result<bool, AgentError>;
}

pub(crate) trait ProcessLauncher: Send + Sync {
    fn spawn_update_apply(
        &self,
        version: &str,
        new_bin: &Path,
        target_bin: &Path,
        result_file: &Path,
        staging_dir: &tempfile::TempDir,
    ) -> Result<Box<dyn UpdateProcess>, AgentError>;

    fn spawn_uninstall_apply(&self) -> Result<Box<dyn UpdateProcess>, AgentError>;
}

pub(crate) struct SystemLauncher;

impl ProcessLauncher for SystemLauncher {
    fn spawn_update_apply(
        &self,
        version: &str,
        new_bin: &Path,
        target_bin: &Path,
        result_file: &Path,
        staging_dir: &tempfile::TempDir,
    ) -> Result<Box<dyn UpdateProcess>, AgentError> {
        let args = [
            OsString::from("update-apply"),
            OsString::from("--version"),
            OsString::from(version),
            OsString::from("--new-bin"),
            new_bin.as_os_str().to_owned(),
            OsString::from("--target-bin"),
            target_bin.as_os_str().to_owned(),
            OsString::from("--result-file"),
            result_file.as_os_str().to_owned(),
            OsString::from("--staging-dir"),
            staging_dir.path().as_os_str().to_owned(),
        ];
        spawn_detached("update", Some(staging_dir), &args)
    }

    fn spawn_uninstall_apply(&self) -> Result<Box<dyn UpdateProcess>, AgentError> {
        let args = [OsString::from("uninstall-apply")];
        #[cfg(target_os = "linux")]
        if uses_openrc() {
            return Ok(Box::new(OpenRcSupervisor(spawn_openrc_helper(&args)?)));
        }
        spawn_detached("uninstall", None, &args)
    }
}

#[cfg(any(target_os = "linux", test))]
struct UpdateUnit(String);

#[cfg(any(target_os = "linux", test))]
#[derive(Debug)]
struct UpdateLaunchInterrupted(String, String);

#[cfg(any(target_os = "linux", test))]
impl std::fmt::Display for UpdateLaunchInterrupted {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[cfg(any(target_os = "linux", test))]
impl std::error::Error for UpdateLaunchInterrupted {}

#[cfg(target_os = "linux")]
fn uses_openrc() -> bool {
    !Path::new("/run/systemd/system").is_dir() && Path::new("/etc/init.d/pikalot-agent").is_file()
}

#[cfg(target_os = "linux")]
struct OpenRcSupervisor(std::process::Child);

#[cfg(target_os = "linux")]
impl UpdateProcess for OpenRcSupervisor {
    fn has_exited(&mut self) -> Result<bool, AgentError> {
        Ok(self.0.try_wait()?.is_some())
    }
}

#[cfg(target_os = "linux")]
fn spawn_openrc_helper(args: &[OsString]) -> Result<std::process::Child, AgentError> {
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;

    let mut command = Command::new(env::current_exe()?);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // 与节点服务分离会话，确保停止节点后仍能执行升级或卸载。
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() == -1 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        });
    }
    Ok(command.spawn()?)
}

#[cfg(any(target_os = "linux", test))]
impl UpdateProcess for UpdateUnit {
    fn has_exited(&mut self) -> Result<bool, AgentError> {
        let output = Command::new("systemctl")
            .args([
                "show",
                "--property=LoadState",
                "--property=ActiveState",
                "--",
                &self.0,
            ])
            .output()?;
        if !output.status.success() {
            return Err(format!(
                "systemctl show {} 失败（{}）：{}",
                self.0,
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            )
            .into());
        }
        update_unit_has_exited(std::str::from_utf8(&output.stdout)?)
            .ok_or_else(|| format!("无法识别更新单元 {} 的状态", self.0).into())
    }
}

#[cfg(any(target_os = "linux", test))]
fn update_unit_has_exited(properties: &str) -> Option<bool> {
    let mut load_state = None;
    let mut active_state = None;
    for line in properties.lines() {
        match line.split_once('=') {
            Some(("LoadState", value)) if load_state.is_none() => load_state = Some(value),
            Some(("ActiveState", value)) if active_state.is_none() => active_state = Some(value),
            _ => return None,
        }
    }
    match (load_state?, active_state?) {
        ("loaded", "inactive" | "failed") | ("not-found", "inactive") => Some(true),
        (
            "loaded",
            "active" | "activating" | "deactivating" | "reloading" | "refreshing" | "maintenance",
        ) => Some(false),
        _ => None,
    }
}

#[cfg(windows)]
struct WindowsSupervisor(std::process::Child);

#[cfg(windows)]
impl UpdateProcess for WindowsSupervisor {
    fn has_exited(&mut self) -> Result<bool, AgentError> {
        let Some(status) = self.0.try_wait()? else {
            return Ok(false);
        };
        if !status.success() {
            tracing::warn!(%status, "Windows 更新监督进程异常退出");
        }
        Ok(true)
    }
}

#[cfg(target_os = "linux")]
fn spawn_detached(
    kind: &str,
    _staging_dir: Option<&tempfile::TempDir>,
    args: &[OsString],
) -> Result<Box<dyn UpdateProcess>, AgentError> {
    if uses_openrc() {
        return Ok(Box::new(OpenRcSupervisor(spawn_openrc_helper(args)?)));
    }
    let exe = env::current_exe()?;
    let unit = format!("pikalot-agent-{kind}-{}", uuid::Uuid::new_v4().simple());
    let output = systemd_run_command(kind, &unit, &exe, args).output()?;
    if !output.status.success() {
        use std::os::unix::process::ExitStatusExt;

        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        let detail = if stderr.is_empty() {
            format!("systemd-run 退出码：{}", output.status)
        } else {
            stderr
        };
        if output.status.signal().is_some() {
            return Err(Box::new(UpdateLaunchInterrupted(
                detail,
                format!("{unit}.service"),
            )));
        }
        return Err(detail.into());
    }
    Ok(Box::new(UpdateUnit(format!("{unit}.service"))))
}

#[cfg(any(target_os = "linux", test))]
fn systemd_run_command(_kind: &str, unit: &str, exe: &Path, args: &[OsString]) -> Command {
    let mut command = Command::new("systemd-run");
    command
        .arg(format!("--unit={unit}"))
        .arg("--collect")
        .arg("--no-block");
    command.arg("--").arg(exe).args(args);
    command
}

#[cfg(windows)]
fn spawn_detached(
    kind: &str,
    staging_dir: Option<&tempfile::TempDir>,
    args: &[OsString],
) -> Result<Box<dyn UpdateProcess>, AgentError> {
    let uninstall_dir = match staging_dir {
        Some(_) => None,
        None => Some(
            tempfile::Builder::new()
                .prefix("pikalot-uninstall-")
                .tempdir()?,
        ),
    };
    let staging_dir = staging_dir
        .or(uninstall_dir.as_ref())
        .expect("应有暂存目录");
    let mut supervisor = start_windows_supervisor(kind, staging_dir, args)?;
    if let Err(error) = confirm_windows_supervisor(&mut supervisor) {
        // 关闭提交管道后，监督进程会让尚未执行的辅助进程退出并回收目录。
        let status = supervisor.wait()?;
        return Err(format!("Windows 辅助进程启动握手失败（{status}）：{error}").into());
    }
    if let Some(uninstall_dir) = uninstall_dir {
        // 卸载启动后的目录归监督进程所有。
        let _ = uninstall_dir.keep();
    }
    Ok(Box::new(WindowsSupervisor(supervisor)))
}

#[cfg(windows)]
const WINDOWS_SUPERVISOR_SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
[Console]::InputEncoding = [System.Text.UTF8Encoding]::new($false)
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
$helper = [System.Diagnostics.Process]::new()
$started = $false
$confirmed = $false
try {
    try {
        $helper.StartInfo.FileName = $env:PIKALOT_LIFECYCLE_EXE
        $helper.StartInfo.Arguments = $env:PIKALOT_LIFECYCLE_ARGS
        $helper.StartInfo.UseShellExecute = $false
        $helper.StartInfo.CreateNoWindow = $true
        $helper.StartInfo.RedirectStandardInput = $true
        $helper.StartInfo.RedirectStandardOutput = $true
        $helper.StartInfo.EnvironmentVariables['PIKALOT_LIFECYCLE_SUPERVISED'] = '1'
        $started = $helper.Start()
        if (!$started) {
            throw 'Failed to start lifecycle helper'
        }
        $helper.BeginOutputReadLine()
        [Console]::Out.WriteLine('started')
        [Console]::Out.Flush()
        $confirmed = $true
        if ([Console]::In.ReadLine() -eq 'commit') {
            $helper.StandardInput.WriteLine('commit')
        }
    } finally {
        if ($started) {
            try {
                $helper.StandardInput.Close()
            } finally {
                $helper.WaitForExit()
            }
        }
        $helper.Dispose()
        $path = $env:PIKALOT_LIFECYCLE_STAGE
        if ([System.IO.File]::GetAttributes($path) -band [System.IO.FileAttributes]::ReparsePoint) {
            throw 'Lifecycle staging directory became a reparse point'
        }
        [System.IO.Directory]::Delete($path, $true)
    }
} catch {
    if ($confirmed) {
        [Console]::Error.WriteLine($_.Exception.Message)
    } else {
        [Console]::Out.WriteLine($_.Exception.Message)
    }
    exit 1
}
"#;

#[cfg(windows)]
fn start_windows_supervisor(
    kind: &str,
    staging_dir: &tempfile::TempDir,
    args: &[OsString],
) -> Result<std::process::Child, AgentError> {
    use std::os::windows::{ffi::OsStringExt, process::CommandExt};
    use std::process::Stdio;
    use windows_sys::Win32::System::{
        SystemInformation::GetSystemDirectoryW, Threading::CREATE_NO_WINDOW,
    };

    let path = staging_dir.path();
    let canonical_path = fs::canonicalize(path)?;
    let temp_dir = fs::canonicalize(env::temp_dir())?;
    if !path.is_absolute()
        || canonical_path.parent() != Some(temp_dir.as_path())
        || canonical_path.file_name() != path.file_name()
    {
        return Err("Windows 辅助进程暂存目录不在系统临时目录下".into());
    }

    let mut system_dir = [0; 260];
    let len = unsafe { GetSystemDirectoryW(system_dir.as_mut_ptr(), system_dir.len() as u32) };
    if len == 0 {
        return Err(io::Error::last_os_error().into());
    }
    if len as usize >= system_dir.len() {
        return Err("Windows 系统目录超出路径长度上限".into());
    }
    let powershell = PathBuf::from(OsString::from_wide(&system_dir[..len as usize]))
        .join(r"WindowsPowerShell\v1.0\powershell.exe");
    let current_exe = env::current_exe()?;
    let helper_exe = path.join(format!("pikalot-agent-{kind}.exe"));
    fs::copy(&current_exe, &helper_exe)?;
    Command::new(powershell)
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command"])
        .raw_arg(format!("\"{WINDOWS_SUPERVISOR_SCRIPT}\""))
        .env("PIKALOT_LIFECYCLE_EXE", &helper_exe)
        .env("PIKALOT_LIFECYCLE_ARGS", windows_process_arguments(args))
        .env("PIKALOT_LIFECYCLE_STAGE", path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|error| format!("启动 Windows 清理监督进程失败：{error}").into())
}

#[cfg(windows)]
fn windows_process_arguments(args: &[OsString]) -> OsString {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    const BACKSLASH: u16 = b'\\' as u16;
    const QUOTE: u16 = b'"' as u16;
    let mut command_line = Vec::new();
    for arg in args {
        if !command_line.is_empty() {
            command_line.push(b' ' as u16);
        }
        command_line.push(QUOTE);
        let mut backslashes = 0;
        for unit in arg.encode_wide() {
            if unit == BACKSLASH {
                backslashes += 1;
                continue;
            }
            // 引号和末尾反斜杠按 Windows 进程参数规则转义。
            let escapes = if unit == QUOTE {
                backslashes * 2 + 1
            } else {
                backslashes
            };
            command_line.extend(std::iter::repeat_n(BACKSLASH, escapes));
            command_line.push(unit);
            backslashes = 0;
        }
        command_line.extend(std::iter::repeat_n(BACKSLASH, backslashes * 2));
        command_line.push(QUOTE);
    }
    OsString::from_wide(&command_line)
}

#[cfg(windows)]
fn confirm_windows_supervisor(supervisor: &mut std::process::Child) -> Result<(), AgentError> {
    use std::io::{BufRead, BufReader};

    let mut input = supervisor.stdin.take().expect("监督进程应有提交管道");
    let output = supervisor.stdout.take().expect("监督进程应有确认管道");
    let mut confirmation = String::new();
    BufReader::new(output).read_line(&mut confirmation)?;
    if !matches!(confirmation.as_str(), "started\r\n" | "started\n") {
        let detail = confirmation.trim();
        return Err(if detail.is_empty() {
            "未收到辅助进程启动确认"
        } else {
            detail
        }
        .to_owned()
        .into());
    }
    input.write_all(b"commit\n")?;
    Ok(())
}

#[cfg(windows)]
fn wait_for_windows_supervisor() -> Result<(), AgentError> {
    if env::var_os("PIKALOT_LIFECYCLE_SUPERVISED").is_some() {
        let mut command = String::new();
        io::stdin().read_line(&mut command)?;
        if !matches!(command.as_str(), "commit\r\n" | "commit\n") {
            return Err("Windows 清理监督进程未授权执行".into());
        }
    }
    Ok(())
}

pub(crate) struct LifecycleManager {
    release_api: String,
    download_base: String,
    current_version: String,
    target_bin: Option<PathBuf>,
    result_file: Option<PathBuf>,
    launcher: Arc<dyn ProcessLauncher>,
    state: Mutex<LifecycleState>,
    result_lock: tokio::sync::Mutex<()>,
    result_ready: Notify,
}

impl Default for LifecycleManager {
    fn default() -> Self {
        Self {
            release_api: RELEASE_API.into(),
            download_base: REPO_URL.into(),
            current_version: AGENT_VERSION.into(),
            target_bin: None,
            result_file: None,
            launcher: Arc::new(SystemLauncher),
            state: Mutex::new(LifecycleState::Idle),
            result_lock: tokio::sync::Mutex::new(()),
            result_ready: Notify::new(),
        }
    }
}

impl LifecycleManager {
    #[cfg(test)]
    pub(crate) fn for_test(
        download_base: String,
        current_version: String,
        target_bin: PathBuf,
        result_file: PathBuf,
        launcher: Arc<dyn ProcessLauncher>,
    ) -> Self {
        Self {
            release_api: download_base.clone(),
            download_base,
            current_version,
            target_bin: Some(target_bin),
            result_file: Some(result_file),
            launcher,
            state: Mutex::new(LifecycleState::Idle),
            result_lock: tokio::sync::Mutex::new(()),
            result_ready: Notify::new(),
        }
    }

    pub(crate) fn release_api(&self) -> &str {
        &self.release_api
    }

    pub(crate) fn download_base(&self) -> &str {
        &self.download_base
    }

    pub(crate) fn current_version(&self) -> &str {
        &self.current_version
    }

    pub(crate) fn is_idle(&self) -> bool {
        matches!(
            *self.refresh_update_state(self.state.lock().unwrap()),
            LifecycleState::Idle
        )
    }

    fn refresh_update_state<'a>(
        &'a self,
        mut state: MutexGuard<'a, LifecycleState>,
    ) -> MutexGuard<'a, LifecycleState> {
        if !matches!(*state, LifecycleState::ApplyingUpdate(..)) {
            return state;
        }

        // 查询期间继续占用更新状态，但不持锁执行系统命令。
        let LifecycleState::ApplyingUpdate(mut process, staging_dir) =
            std::mem::replace(&mut *state, LifecycleState::CheckingUpdate)
        else {
            unreachable!()
        };
        drop(state);
        let exited = process.has_exited();
        let mut state = self.state.lock().unwrap();
        *state = match exited {
            Ok(true) => LifecycleState::UpdateFinished(staging_dir),
            Ok(false) => LifecycleState::ApplyingUpdate(process, staging_dir),
            Err(error) => {
                tracing::warn!(%error, "检查独立更新进程是否退出失败");
                LifecycleState::ApplyingUpdate(process, staging_dir)
            }
        };
        state
    }

    fn resolve_target_bin(&self) -> Result<PathBuf, AgentError> {
        match &self.target_bin {
            Some(path) => Ok(path.clone()),
            None => default_target_bin(),
        }
    }

    fn resolve_result_file(&self) -> Result<PathBuf, AgentError> {
        match &self.result_file {
            Some(path) => Ok(path.clone()),
            None => default_result_file(),
        }
    }

    pub(crate) async fn report_pending_result(self: Arc<Self>, session: Session) {
        let result_file = self.resolve_result_file();
        if let Err(error) = &result_file {
            tracing::warn!(%error, "无法解析更新结果文件路径");
        }
        let deadline = TokioInstant::now() + PENDING_RESULT_WINDOW;
        let mut polling = result_file.is_ok();
        loop {
            {
                let _guard = self.result_lock.lock().await;
                // 本进程启动的更新由监视器先确认结果，再允许连接读取。
                let (pending, read_file) = match &*self.state.lock().unwrap() {
                    LifecycleState::PendingUpdateResult(result) => (Some(result.clone()), false),
                    LifecycleState::Idle | LifecycleState::Uninstalling(_) => (None, true),
                    _ => (None, false),
                };
                if let Some(result) = pending {
                    if session
                        .send_confirmed(Payload::UpdateResult(result))
                        .await
                        .is_err()
                    {
                        return;
                    }
                    *self.state.lock().unwrap() = LifecycleState::Idle;
                } else if let (true, Ok(path)) = (read_file, &result_file) {
                    match Self::report_result_once(&session, path).await {
                        Ok(found) => polling &= !found,
                        Err(error) => {
                            if error.is::<crate::SendError>() {
                                return;
                            }
                            tracing::warn!(%error, "处理更新结果文件失败");
                            polling = false;
                        }
                    }
                }
            }
            let now = TokioInstant::now();
            polling &= now < deadline;
            tokio::select! {
                _ = self.result_ready.notified() => {}
                _ = sleep_until((now + PENDING_RESULT_POLL).min(deadline)), if polling => {}
            }
        }
    }

    async fn report_result_once(session: &Session, path: &Path) -> Result<bool, AgentError> {
        let Some(result) = read_update_result(path)? else {
            return Ok(false);
        };
        session.send(Payload::UpdateResult(result)).await?;
        remove_if_exists(path)?;
        Ok(true)
    }

    async fn monitor_update(self: Arc<Self>, version: String) {
        loop {
            sleep(PENDING_RESULT_POLL).await;
            let staging_dir = {
                let mut state = self.refresh_update_state(self.state.lock().unwrap());
                if !matches!(*state, LifecycleState::UpdateFinished(_)) {
                    continue;
                }
                let LifecycleState::UpdateFinished(path) =
                    std::mem::replace(&mut *state, LifecycleState::CheckingUpdate)
                else {
                    unreachable!()
                };
                path
            };
            let _ = fs::remove_dir_all(&staging_dir);
            {
                let _guard = self.result_lock.lock().await;
                let result = UpdateResultRecord {
                    version: version.clone(),
                    status: "download_failed".into(),
                    error: "独立更新进程未完成更新".into(),
                };
                let state = match self.resolve_result_file().and_then(|path| {
                    if !path.try_exists()? {
                        write_update_result(&path, &result)?;
                    }
                    Ok(())
                }) {
                    Ok(()) => LifecycleState::Idle,
                    Err(error) => {
                        tracing::warn!(%error, "处理更新结果文件失败");
                        LifecycleState::PendingUpdateResult(UpdateResult {
                            version,
                            status: UpdateStatus::DownloadFailed as i32,
                            error: result.error,
                        })
                    }
                };
                *self.state.lock().unwrap() = state;
            }
            self.result_ready.notify_one();
            return;
        }
    }

    pub(crate) fn handle_update(
        self: &Arc<Self>,
        session: Session,
        disable_force_update: bool,
        request: UpdateAgent,
    ) {
        {
            let state = self.state.lock().unwrap();
            if matches!(*state, LifecycleState::Uninstalling(_)) {
                tracing::info!(version = %request.version, "卸载进行中，忽略更新指令");
                return;
            }
            if disable_force_update {
                drop(state);
                tokio::spawn(async move {
                    let _ = session
                        .send(Payload::UpdateResult(UpdateResult {
                            version: request.version,
                            status: UpdateStatus::Disabled as i32,
                            error: "节点已禁用强制更新".into(),
                        }))
                        .await;
                });
                return;
            }
            if request.version == self.current_version {
                drop(state);
                tokio::spawn(async move {
                    let _ = session
                        .send(Payload::UpdateResult(UpdateResult {
                            version: request.version,
                            status: UpdateStatus::Succeeded as i32,
                            error: String::new(),
                        }))
                        .await;
                });
                return;
            }
            let mut state = self.refresh_update_state(state);
            if !matches!(*state, LifecycleState::Idle) {
                tracing::info!(version = %request.version, "已有更新任务进行中，忽略重复指令");
                return;
            }
            *state = LifecycleState::PreparingUpdate;
        }

        self.spawn_update(request.version, session, false);
    }

    pub(crate) fn handle_auto_update(self: &Arc<Self>, session: &Session, version: String) {
        if !session.automatic_update_enabled() {
            return;
        }
        {
            let mut state = self.refresh_update_state(self.state.lock().unwrap());
            if !matches!(*state, LifecycleState::Idle) {
                return;
            }
            *state = LifecycleState::PreparingUpdate;
        }
        self.spawn_update(version, session.clone(), true);
    }

    fn spawn_update(self: &Arc<Self>, version: String, session: Session, automatic: bool) {
        let manager = Arc::clone(self);
        tokio::spawn(async move {
            let mirrors = session
                .update_policy()
                .map(|policy| policy.github_mirrors)
                .unwrap_or_else(|| vec![crate::github::DEFAULT_MIRROR.into()]);
            let attempt = async {
                {
                    let _guard = manager.result_lock.lock().await;
                    let pending = async {
                        let path = manager.resolve_result_file()?;
                        Self::report_result_once(&session, &path).await
                    };
                    pending
                        .await
                        .map_err(|error| (UpdateStatus::DownloadFailed, error.to_string()))?;
                }
                manager.execute_update(&version, &mirrors).await
            };
            let (status, error) = match attempt.await {
                Ok((process, staging_dir)) => {
                    *manager.state.lock().unwrap() =
                        LifecycleState::ApplyingUpdate(process, staging_dir);
                    drop(session);
                    manager.monitor_update(version).await;
                    return;
                }
                Err(failure) => {
                    *manager.state.lock().unwrap() = LifecycleState::Idle;
                    manager.result_ready.notify_one();
                    failure
                }
            };
            tracing::warn!(%version, %error, "节点端更新失败");
            if !automatic || status == UpdateStatus::VerifyFailed {
                let _ = session
                    .send(Payload::UpdateResult(UpdateResult {
                        version,
                        status: status as i32,
                        error,
                    }))
                    .await;
            }
        });
    }

    async fn execute_update(
        &self,
        version: &str,
        mirrors: &[String],
    ) -> Result<(Box<dyn UpdateProcess>, PathBuf), (UpdateStatus, String)> {
        let asset =
            asset_name().map_err(|error| (UpdateStatus::DownloadFailed, error.to_string()))?;
        let target_bin = self
            .resolve_target_bin()
            .map_err(|error| (UpdateStatus::DownloadFailed, error.to_string()))?;
        let result_file = self
            .resolve_result_file()
            .map_err(|error| (UpdateStatus::DownloadFailed, error.to_string()))?;

        let prepared = download_and_prepare(&self.download_base, version, asset, mirrors)
            .await
            .map_err(|error| match error {
                PrepareError::Download(msg) => (UpdateStatus::DownloadFailed, msg),
                PrepareError::Verify(msg) => (UpdateStatus::VerifyFailed, msg),
            })?;

        let staging_dir = prepared.staging_dir.path().to_path_buf();
        launch_prepared_update(
            self.launcher.as_ref(),
            version,
            prepared,
            &target_bin,
            &result_file,
        )
        .map(|process| (process, staging_dir))
    }

    pub(crate) fn handle_uninstall(
        self: &Arc<Self>,
        session: Session,
        disable_remote_uninstall: bool,
        request: Uninstall,
    ) {
        if disable_remote_uninstall {
            tokio::spawn(async move {
                let _ = session
                    .send(Payload::UninstallResult(UninstallResult {
                        request_id: request.request_id,
                        status: UninstallStatus::Disabled as i32,
                        error: "节点已禁用远程卸载".into(),
                    }))
                    .await;
            });
            return;
        }

        let (completion, started) = {
            let mut state = self.refresh_update_state(self.state.lock().unwrap());
            match &mut *state {
                LifecycleState::Uninstalling(attempt) => (Ok(attempt.subscribe()), false),
                LifecycleState::PreparingUpdate
                | LifecycleState::ApplyingUpdate(..)
                | LifecycleState::UpdateFinished(_)
                | LifecycleState::CheckingUpdate
                | LifecycleState::PendingUpdateResult(_) => (Err("正在更新".into()), false),
                LifecycleState::Idle => {
                    let process = match self.launcher.spawn_uninstall_apply() {
                        #[cfg(any(target_os = "linux", test))]
                        Err(error) if error.is::<UpdateLaunchInterrupted>() => {
                            let interrupted =
                                error.downcast_ref::<UpdateLaunchInterrupted>().unwrap();
                            Ok(Box::new(UpdateUnit(interrupted.1.clone()))
                                as Box<dyn UpdateProcess>)
                        }
                        result => result,
                    };
                    match process {
                        Ok(process) => {
                            let mut attempt = UninstallAttempt {
                                process: Some(process),
                                completions: Vec::new(),
                            };
                            let completion = attempt.subscribe();
                            *state = LifecycleState::Uninstalling(attempt);
                            (Ok(completion), true)
                        }
                        Err(error) => (Err(format!("启动独立卸载进程失败：{error}")), false),
                    }
                }
            }
        };

        if started {
            tokio::spawn(Arc::clone(self).monitor_uninstall());
        }
        tokio::spawn(async move {
            match completion {
                Ok(completion) => {
                    let _ = session
                        .send_uninstall_accepted(
                            UninstallResult {
                                request_id: request.request_id,
                                status: UninstallStatus::Accepted as i32,
                                error: String::new(),
                            },
                            completion,
                        )
                        .await;
                }
                Err(error) => {
                    let _ = session
                        .send(Payload::UninstallResult(UninstallResult {
                            request_id: request.request_id,
                            status: UninstallStatus::Failed as i32,
                            error,
                        }))
                        .await;
                }
            }
        });
    }

    async fn monitor_uninstall(self: Arc<Self>) {
        loop {
            sleep(PENDING_RESULT_POLL).await;
            let mut process = {
                let mut state = self.state.lock().unwrap();
                let LifecycleState::Uninstalling(attempt) = &mut *state else {
                    unreachable!()
                };
                attempt.process.take().unwrap()
            };
            let exited = process.has_exited();
            let mut state = self.state.lock().unwrap();
            match exited {
                Ok(true) => {
                    // 释放本次尝试的接收端，并在同一临界区开放下一次卸载。
                    *state = LifecycleState::Idle;
                    return;
                }
                Ok(false) => {}
                Err(error) => tracing::warn!(%error, "检查独立卸载进程是否退出失败"),
            }
            let LifecycleState::Uninstalling(attempt) = &mut *state else {
                unreachable!()
            };
            attempt.process = Some(process);
        }
    }
}

#[derive(Debug)]
pub(crate) enum PrepareError {
    Download(String),
    Verify(String),
}

pub(crate) struct PreparedUpdate {
    pub staging_dir: tempfile::TempDir,
    pub new_bin: PathBuf,
}

fn launch_prepared_update(
    launcher: &dyn ProcessLauncher,
    version: &str,
    prepared: PreparedUpdate,
    target_bin: &Path,
    result_file: &Path,
) -> Result<Box<dyn UpdateProcess>, (UpdateStatus, String)> {
    #[cfg(target_os = "linux")]
    let prepared = {
        let mut prepared = prepared;
        prepared.staging_dir.disable_cleanup(true);
        prepared
    };
    match launcher.spawn_update_apply(
        version,
        &prepared.new_bin,
        target_bin,
        result_file,
        &prepared.staging_dir,
    ) {
        Ok(process) => {
            let _ = prepared.staging_dir.keep();
            Ok(process)
        }
        #[cfg(any(target_os = "linux", test))]
        Err(error) if error.is::<UpdateLaunchInterrupted>() => {
            let interrupted = error.downcast_ref::<UpdateLaunchInterrupted>().unwrap();
            let _ = prepared.staging_dir.keep();
            Ok(Box::new(UpdateUnit(interrupted.1.clone())))
        }
        Err(error) => {
            #[cfg(target_os = "linux")]
            cleanup_staging(Some(prepared.staging_dir.path()));
            Err((
                UpdateStatus::DownloadFailed,
                format!("启动独立更新进程失败：{error}"),
            ))
        }
    }
}

pub(crate) fn release_url(
    download_base: &str,
    version: &str,
    asset: &str,
) -> Result<String, AgentError> {
    if version.is_empty()
        || version.contains("..")
        || version.bytes().any(|byte| {
            byte.is_ascii_control()
                || byte.is_ascii_whitespace()
                || matches!(byte, b'/' | b'\\' | b'?' | b'#')
        })
    {
        return Err(format!("非法版本号：{version}").into());
    }
    let tag = format!("agent-v{version}");
    let encoded_tag = tag.replace('+', "%2B");
    let base = download_base.trim_end_matches('/');
    Ok(format!("{base}/releases/download/{encoded_tag}/{asset}"))
}

pub(crate) fn parse_sha256sums(content: &str, asset_name: &str) -> Option<String> {
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.len() <= 65 {
            continue;
        }
        let (digest, rest) = line.split_at(64);
        if !digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            continue;
        }
        if !rest.starts_with(|ch: char| ch.is_ascii_whitespace()) {
            continue;
        }
        let file = rest.trim_start();
        let file = file.strip_prefix('*').unwrap_or(file);
        if file == asset_name {
            return Some(digest.to_ascii_lowercase());
        }
    }
    None
}

pub(crate) async fn download_and_prepare(
    download_base: &str,
    version: &str,
    asset_name: &str,
    mirrors: &[String],
) -> Result<PreparedUpdate, PrepareError> {
    let sums_url = release_url(download_base, version, CHECKSUMS_NAME)
        .map_err(|error| PrepareError::Download(error.to_string()))?;
    let asset_url = release_url(download_base, version, asset_name)
        .map_err(|error| PrepareError::Download(error.to_string()))?;

    let client = reqwest::Client::builder()
        .user_agent("Pikalot-Agent")
        .retry(reqwest::retry::never())
        .timeout(DOWNLOAD_TIMEOUT)
        .build()
        .map_err(|error| PrepareError::Download(format!("创建下载客户端失败：{error}")))?;

    let prefixes = crate::github::prefixes_for(&client, download_base, mirrors).await;
    crate::github::try_prefixes(&prefixes, |prefix| {
        let sums_url = format!("{prefix}{sums_url}");
        let asset_url = format!("{prefix}{asset_url}");
        let client = &client;
        async move { prepare_from_mirror(client, &sums_url, &asset_url, asset_name).await }
    })
    .await
}

async fn prepare_from_mirror(
    client: &reqwest::Client,
    sums_url: &str,
    asset_url: &str,
    asset_name: &str,
) -> Result<PreparedUpdate, PrepareError> {
    let staging_dir = tempfile::Builder::new()
        .prefix("pikalot-update-")
        .tempdir()
        .map_err(|error| PrepareError::Download(format!("创建临时目录失败：{error}")))?;

    let asset_path = staging_dir.path().join(asset_name);

    let (expected_hash, actual_hash) = timeout(DOWNLOAD_TIMEOUT, async {
        let sums_text = download_text(client, sums_url, CHECKSUMS_NAME, CHECKSUMS_LIMIT).await?;
        let expected = parse_sha256sums(&sums_text, asset_name).ok_or_else(|| {
            PrepareError::Verify(format!("SHA256SUMS 中缺少资产 {asset_name} 的摘要"))
        })?;
        let actual = download_file_and_hash(client, asset_url, &asset_path).await?;
        Ok::<_, PrepareError>((expected, actual))
    })
    .await
    .map_err(|_| PrepareError::Download("下载超时（超过 10 分钟）".into()))??;

    if actual_hash != expected_hash {
        return Err(PrepareError::Verify(format!(
            "SHA-256 校验不匹配：期望 {expected_hash}，实际 {actual_hash}"
        )));
    }

    let extract_dir = staging_dir.path().join("extracted");
    fs::create_dir_all(&extract_dir)
        .map_err(|error| PrepareError::Download(format!("创建解压目录失败：{error}")))?;
    let new_bin = extract_binary(&asset_path, &extract_dir)
        .map_err(|error| PrepareError::Download(format!("解包更新资产失败：{error}")))?;

    Ok(PreparedUpdate {
        staging_dir,
        new_bin,
    })
}

pub(crate) async fn download_text(
    client: &reqwest::Client,
    url: &str,
    resource: &str,
    limit: usize,
) -> Result<String, PrepareError> {
    let mut response = client.get(url).send().await.map_err(|error| {
        PrepareError::Download(format!("下载 {url} 失败：{}", error.without_url()))
    })?;
    if !response.status().is_success() {
        return Err(PrepareError::Download(format!(
            "下载 {url} 返回状态 {}",
            response.status()
        )));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| {
        PrepareError::Download(format!("读取 {url} 失败：{}", error.without_url()))
    })? {
        if bytes.len().saturating_add(chunk.len()) > limit {
            return Err(PrepareError::Download(format!("{resource} 超过大小上限")));
        }
        bytes.extend_from_slice(&chunk);
    }
    String::from_utf8(bytes)
        .map_err(|error| PrepareError::Verify(format!("{resource} 非有效 UTF-8：{error}")))
}

async fn download_file_and_hash(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
) -> Result<String, PrepareError> {
    let mut response = client.get(url).send().await.map_err(|error| {
        PrepareError::Download(format!("下载 {url} 失败：{}", error.without_url()))
    })?;
    if !response.status().is_success() {
        return Err(PrepareError::Download(format!(
            "下载 {url} 返回状态 {}",
            response.status()
        )));
    }
    let mut file = File::create(dest)
        .map_err(|error| PrepareError::Download(format!("创建下载文件失败：{error}")))?;
    let mut hasher = Sha256::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| {
        PrepareError::Download(format!("读取 {url} 失败：{}", error.without_url()))
    })? {
        file.write_all(&chunk)
            .map_err(|error| PrepareError::Download(format!("写入下载文件失败：{error}")))?;
        hasher.update(&chunk);
    }
    file.flush()
        .map_err(|error| PrepareError::Download(format!("刷新下载文件失败：{error}")))?;
    Ok(hex_lower(&hasher.finalize()))
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

#[cfg(windows)]
fn extract_binary(archive_path: &Path, extract_dir: &Path) -> Result<PathBuf, AgentError> {
    let file = File::open(archive_path)?;
    let mut archive = zip::ZipArchive::new(file)?;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        if entry.is_dir() {
            continue;
        }
        let Some(safe_path) = entry.enclosed_name() else {
            return Err("压缩包包含非法路径".into());
        };
        if safe_path.file_name().and_then(|name| name.to_str()) == Some(BIN_NAME) {
            let out_path = extract_dir.join(BIN_NAME);
            let mut out_file = File::create(&out_path)?;
            io::copy(&mut entry, &mut out_file)?;
            out_file.sync_all()?;
            return Ok(out_path);
        }
    }
    Err(format!("压缩包中未找到 {BIN_NAME}").into())
}

#[cfg(target_os = "linux")]
fn extract_binary(archive_path: &Path, extract_dir: &Path) -> Result<PathBuf, AgentError> {
    use std::os::unix::fs::PermissionsExt;

    let file = File::open(archive_path)?;
    let decoder = flate2::read::GzDecoder::new(file);
    let mut archive = tar::Archive::new(decoder);
    for entry in archive.entries()? {
        let mut entry = entry?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let path = entry.path()?;
        if path.is_absolute()
            || path
                .components()
                .any(|component| matches!(component, std::path::Component::ParentDir))
        {
            return Err("压缩包包含非法路径".into());
        }
        if path.file_name().and_then(|name| name.to_str()) == Some(BIN_NAME) {
            let out_path = extract_dir.join(BIN_NAME);
            let mut out_file = File::create(&out_path)?;
            io::copy(&mut entry, &mut out_file)?;
            out_file.set_permissions(fs::Permissions::from_mode(0o755))?;
            out_file.sync_all()?;
            return Ok(out_path);
        }
    }
    Err(format!("压缩包中未找到 {BIN_NAME}").into())
}

pub(crate) trait ServiceControl {
    fn stop(&mut self) -> Result<(), AgentError>;
    fn start(&mut self) -> Result<(), AgentError>;
    fn is_running(&mut self) -> Result<bool, AgentError>;
}

#[derive(Default)]
pub(crate) struct SystemServiceControl {
    #[cfg(target_os = "linux")]
    openrc_pid: Option<u32>,
}

#[cfg(target_os = "linux")]
impl ServiceControl for SystemServiceControl {
    fn stop(&mut self) -> Result<(), AgentError> {
        self.openrc_pid = None;
        if uses_openrc() {
            run_service_command("rc-service", &[SERVICE_NAME, "stop"])
        } else {
            run_service_command("systemctl", &["stop", SERVICE_NAME])
        }
    }

    fn start(&mut self) -> Result<(), AgentError> {
        if uses_openrc() {
            run_service_command("rc-service", &[SERVICE_NAME, "start"])?;
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                if let Some(pid) = openrc_agent_pid()? {
                    self.openrc_pid = Some(pid);
                    return Ok(());
                }
                if Instant::now() >= deadline {
                    return Err("OpenRC 节点进程未启动".into());
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        run_service_command("systemctl", &["start", SERVICE_NAME])
    }

    fn is_running(&mut self) -> Result<bool, AgentError> {
        if uses_openrc() {
            return Ok(self.openrc_pid.is_some() && openrc_agent_pid()? == self.openrc_pid);
        }
        let status = Command::new("systemctl")
            .args(["is-active", "--quiet", SERVICE_NAME])
            .status()?;
        Ok(status.success())
    }
}

#[cfg(target_os = "linux")]
fn openrc_agent_pid() -> Result<Option<u32>, AgentError> {
    let supervisor = match fs::read_to_string("/run/pikalot-agent.pid") {
        Ok(value) => value,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let supervisor: u32 = supervisor.trim().parse()?;
    let children =
        match fs::read_to_string(format!("/proc/{supervisor}/task/{supervisor}/children")) {
            Ok(value) => value,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
    let mut pids = children.split_whitespace();
    let Some(pid) = pids.next() else {
        return Ok(None);
    };
    if pids.next().is_some() {
        return Ok(None);
    }
    Ok(Some(pid.parse()?))
}

#[cfg(target_os = "linux")]
fn run_service_command(command: &str, args: &[&str]) -> Result<(), AgentError> {
    let output = Command::new(command).args(args).output()?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        let detail = if stderr.is_empty() {
            format!(
                "{command} {} 失败（退出码 {}）",
                args.join(" "),
                output.status
            )
        } else {
            stderr
        };
        return Err(detail.into());
    }
    Ok(())
}

#[cfg(windows)]
impl ServiceControl for SystemServiceControl {
    fn stop(&mut self) -> Result<(), AgentError> {
        use windows_service::{
            service::{ServiceAccess, ServiceState},
            service_manager::{ServiceManager, ServiceManagerAccess},
        };

        let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
        let service = manager.open_service(
            SERVICE_NAME,
            ServiceAccess::STOP | ServiceAccess::QUERY_STATUS,
        )?;
        if service.query_status()?.current_state == ServiceState::Stopped {
            return Ok(());
        }
        service.stop()?;
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            if service.query_status()?.current_state == ServiceState::Stopped {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        Err(format!("等待服务 {SERVICE_NAME} 停止超时").into())
    }

    fn start(&mut self) -> Result<(), AgentError> {
        use windows_service::{
            service::{ServiceAccess, ServiceState},
            service_manager::{ServiceManager, ServiceManagerAccess},
        };

        let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
        let service = manager.open_service(
            SERVICE_NAME,
            ServiceAccess::START | ServiceAccess::QUERY_STATUS,
        )?;
        if service.query_status()?.current_state == ServiceState::Running {
            return Ok(());
        }
        service.start::<&str>(&[])?;
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            match service.query_status()?.current_state {
                ServiceState::Running => return Ok(()),
                ServiceState::Stopped => {
                    return Err(format!("服务 {SERVICE_NAME} 启动后立即退出").into());
                }
                _ => std::thread::sleep(Duration::from_millis(500)),
            }
        }
        Err(format!("等待服务 {SERVICE_NAME} 启动超时").into())
    }

    fn is_running(&mut self) -> Result<bool, AgentError> {
        use windows_service::{
            service::{ServiceAccess, ServiceState},
            service_manager::{ServiceManager, ServiceManagerAccess},
        };

        let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
        let service = manager.open_service(SERVICE_NAME, ServiceAccess::QUERY_STATUS)?;
        Ok(service.query_status()?.current_state == ServiceState::Running)
    }
}

pub(crate) struct UpdateApplyOptions {
    pub version: String,
    pub new_bin: PathBuf,
    pub target_bin: PathBuf,
    pub result_file: PathBuf,
    pub staging_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ApplyOutcome {
    Succeeded,
    RolledBack(String),
}

pub fn run_update_apply(args: impl IntoIterator<Item = OsString>) -> Result<(), AgentError> {
    #[cfg(windows)]
    wait_for_windows_supervisor()?;

    let mut version = None;
    let mut new_bin = None;
    let mut target_bin = None;
    let mut result_file = None;
    let mut staging_dir = None;

    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        let mut next_val = || iter.next().ok_or("update-apply 参数缺少值");
        match arg.to_str() {
            Some("--version") => {
                version = Some(
                    next_val()?
                        .into_string()
                        .map_err(|_| "--version 须为 UTF-8")?,
                );
            }
            Some("--new-bin") => new_bin = Some(PathBuf::from(next_val()?)),
            Some("--target-bin") => target_bin = Some(PathBuf::from(next_val()?)),
            Some("--result-file") => result_file = Some(PathBuf::from(next_val()?)),
            Some("--staging-dir") => staging_dir = Some(PathBuf::from(next_val()?)),
            _ => return Err("未知 update-apply 参数".into()),
        }
    }

    let opts = UpdateApplyOptions {
        version: version.ok_or("update-apply 缺少 --version")?,
        new_bin: new_bin.ok_or("update-apply 缺少 --new-bin")?,
        target_bin: match target_bin {
            Some(path) => path,
            None => default_target_bin()?,
        },
        result_file: match result_file {
            Some(path) => path,
            None => default_result_file()?,
        },
        staging_dir,
    };

    let mut controller = SystemServiceControl::default();
    match apply_update(&opts, &mut controller, HEALTH_WINDOW, HEALTH_POLL)? {
        ApplyOutcome::Succeeded => Ok(()),
        ApplyOutcome::RolledBack(reason) => Err(reason.into()),
    }
}

pub(crate) fn apply_update(
    opts: &UpdateApplyOptions,
    controller: &mut dyn ServiceControl,
    health_window: Duration,
    poll_interval: Duration,
) -> Result<ApplyOutcome, AgentError> {
    let result = apply_update_inner(opts, controller, health_window, poll_interval);
    cleanup_staging(opts.staging_dir.as_deref());
    result
}

fn apply_update_inner(
    opts: &UpdateApplyOptions,
    controller: &mut dyn ServiceControl,
    health_window: Duration,
    poll_interval: Duration,
) -> Result<ApplyOutcome, AgentError> {
    let backup_bin = backup_path(&opts.target_bin);
    controller.stop()?;

    if let Err(replace_err) = replace_binary(&opts.target_bin, &opts.new_bin, &backup_bin) {
        let reason = format!("替换程序失败：{replace_err}");
        let _ = rollback_binary(&opts.target_bin, &backup_bin);
        let _ = write_update_result(
            &opts.result_file,
            &UpdateResultRecord {
                version: opts.version.clone(),
                status: "rolled_back".into(),
                error: reason.clone(),
            },
        );
        let _ = controller.start();
        return Ok(ApplyOutcome::RolledBack(reason));
    }

    let failure = match controller.start() {
        Ok(()) => wait_healthy(controller, health_window, poll_interval),
        Err(error) => Some(format!("新版本启动失败：{error}")),
    };

    if let Some(reason) = failure {
        let _ = controller.stop();
        rollback_binary(&opts.target_bin, &backup_bin)?;
        write_update_result(
            &opts.result_file,
            &UpdateResultRecord {
                version: opts.version.clone(),
                status: "rolled_back".into(),
                error: reason.clone(),
            },
        )?;
        controller.start()?;
        return Ok(ApplyOutcome::RolledBack(reason));
    }

    let _ = remove_if_exists(&backup_bin);
    write_update_result(
        &opts.result_file,
        &UpdateResultRecord {
            version: opts.version.clone(),
            status: "succeeded".into(),
            error: String::new(),
        },
    )?;
    Ok(ApplyOutcome::Succeeded)
}

fn wait_healthy(
    controller: &mut dyn ServiceControl,
    health_window: Duration,
    poll_interval: Duration,
) -> Option<String> {
    let start = Instant::now();
    let step = poll_interval.max(Duration::from_millis(10));
    while start.elapsed() < health_window {
        let remaining = health_window.saturating_sub(start.elapsed());
        std::thread::sleep(step.min(remaining));
        match controller.is_running() {
            Ok(true) => {}
            Ok(false) => {
                return Some(format!(
                    "新版本在 {} 秒内退出",
                    start.elapsed().as_secs().max(1)
                ));
            }
            Err(error) => return Some(format!("检查新版本运行状态失败：{error}")),
        }
    }
    None
}

fn backup_path(target_bin: &Path) -> PathBuf {
    let mut name = target_bin
        .file_name()
        .expect("目标程序路径有文件名")
        .to_os_string();
    name.push(".old");
    target_bin.with_file_name(name)
}

fn staging_new_path(target_bin: &Path) -> PathBuf {
    let mut name = target_bin
        .file_name()
        .expect("目标程序路径有文件名")
        .to_os_string();
    name.push(".new");
    target_bin.with_file_name(name)
}

fn replace_binary(target_bin: &Path, new_bin: &Path, backup_bin: &Path) -> Result<(), AgentError> {
    let parent = target_bin.parent().ok_or("目标程序路径缺少父目录")?;
    fs::create_dir_all(parent)?;
    let staged_new = staging_new_path(target_bin);
    remove_if_exists(&staged_new)?;
    {
        let mut src = File::open(new_bin)?;
        let mut dst = File::create(&staged_new)?;
        io::copy(&mut src, &mut dst)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            dst.set_permissions(fs::Permissions::from_mode(0o755))?;
        }
        dst.sync_all()?;
    }

    remove_if_exists(backup_bin)?;
    if target_bin.exists() {
        fs::rename(target_bin, backup_bin)?;
    }
    if let Err(error) = fs::rename(&staged_new, target_bin) {
        let _ = remove_if_exists(&staged_new);
        return Err(error.into());
    }
    Ok(())
}

fn rollback_binary(target_bin: &Path, backup_bin: &Path) -> Result<(), AgentError> {
    if !backup_bin.exists() {
        return Ok(());
    }
    remove_if_exists(target_bin)?;
    fs::rename(backup_bin, target_bin)?;
    Ok(())
}

fn remove_if_exists(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn cleanup_staging(_staging_dir: Option<&Path>) {
    #[cfg(target_os = "linux")]
    if let Some(dir) = _staging_dir {
        let _ = fs::remove_dir_all(dir);
    }
}

pub fn run_uninstall_apply(args: impl IntoIterator<Item = OsString>) -> Result<(), AgentError> {
    #[cfg(windows)]
    wait_for_windows_supervisor()?;

    if args.into_iter().next().is_some() {
        return Err("uninstall-apply 不接受额外参数".into());
    }
    std::thread::sleep(UNINSTALL_DELAY);
    uninstall_system()
}

#[cfg(target_os = "linux")]
fn uninstall_system() -> Result<(), AgentError> {
    uninstall_linux(
        Path::new("/usr/local/bin/pika"),
        Path::new("/opt/pikalot/master/pikalot-master"),
        &default_install_dir()?,
        &default_config_dir()?,
        || {
            if uses_openrc() {
                run_service_command("rc-service", &[SERVICE_NAME, "stop"])?;
                if Path::new("/etc/runlevels/default/pikalot-agent").is_symlink() {
                    run_service_command("rc-update", &["del", SERVICE_NAME, "default"])?;
                }
                remove_if_exists(Path::new("/etc/init.d/pikalot-agent"))?;
                remove_if_exists(Path::new("/var/log/pikalot-agent.log"))?;
            } else {
                let _ = run_service_command("systemctl", &["stop", SERVICE_NAME]);
                let _ = run_service_command("systemctl", &["disable", SERVICE_NAME]);
                remove_if_exists(Path::new("/etc/systemd/system/pikalot-agent.service"))?;
                let _ = run_service_command("systemctl", &["daemon-reload"]);
            }
            Ok(())
        },
    )
}

#[cfg(target_os = "linux")]
fn uninstall_linux(
    entry: &Path,
    master: &Path,
    install_dir: &Path,
    config_dir: &Path,
    uninstall_service: impl FnOnce() -> Result<(), AgentError>,
) -> Result<(), AgentError> {
    crate::manager_entry::remove_linux_entry(entry, master)?;
    uninstall_service()?;

    if install_dir.exists() {
        fs::remove_dir_all(install_dir)?;
    }
    let install_root = install_dir.parent().ok_or("节点端安装目录缺少上级目录")?;
    remove_dir_if_empty(install_root)?;
    let config_file = config_dir.join("agent.toml");
    remove_if_exists(&config_file)?;
    remove_dir_if_empty(config_dir)?;
    Ok(())
}

/// 仅删除空目录：不存在或非空时保留，其他错误上报。
#[cfg(target_os = "linux")]
fn remove_dir_if_empty(path: &Path) -> io::Result<()> {
    match fs::remove_dir(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(windows)]
fn uninstall_system() -> Result<(), AgentError> {
    crate::manager_entry::remove_windows_system_entry()?;
    delete_windows_service()?;
    let install_dir = default_install_dir()?;
    if install_dir.exists() {
        fs::remove_dir_all(&install_dir)?;
    }
    let config_dir = default_config_dir()?;
    if config_dir.exists() {
        fs::remove_dir_all(&config_dir)?;
    }
    Ok(())
}

#[cfg(windows)]
fn delete_windows_service() -> Result<(), AgentError> {
    use windows_service::{
        service::ServiceAccess,
        service_manager::{ServiceManager, ServiceManagerAccess},
    };

    const ERROR_SERVICE_DOES_NOT_EXIST: i32 = 1060;

    let mut controller = SystemServiceControl::default();
    let _ = controller.stop();

    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    let service = match manager.open_service(
        SERVICE_NAME,
        ServiceAccess::DELETE | ServiceAccess::QUERY_STATUS,
    ) {
        Ok(service) => service,
        Err(windows_service::Error::Winapi(error))
            if error.raw_os_error() == Some(ERROR_SERVICE_DOES_NOT_EXIST) =>
        {
            return Ok(());
        }
        Err(error) => return Err(error.into()),
    };
    service.delete()?;
    drop(service);

    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        match manager.open_service(SERVICE_NAME, ServiceAccess::QUERY_STATUS) {
            Err(windows_service::Error::Winapi(error))
                if error.raw_os_error() == Some(ERROR_SERVICE_DOES_NOT_EXIST) =>
            {
                return Ok(());
            }
            _ => std::thread::sleep(Duration::from_millis(500)),
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    include!("lifecycle_tests.rs");

    #[cfg(unix)]
    #[test]
    fn uninstall_entry_removal_failure_preserves_install_and_config() {
        use std::os::fd::AsRawFd;

        let root = tempfile::tempdir().unwrap();
        let install_dir = root.path().join("install");
        let config_dir = root.path().join("config");
        fs::create_dir(&install_dir).unwrap();
        fs::create_dir(&config_dir).unwrap();
        fs::write(install_dir.join("agent"), b"agent").unwrap();
        fs::write(config_dir.join("agent.toml"), b"config").unwrap();
        let entry_file = tempfile::tempfile().unwrap();
        (&entry_file)
            .write_all(b"# Pikalot manager launcher\n")
            .unwrap();
        let entry = PathBuf::from(format!("/proc/self/fd/{}", entry_file.as_raw_fd()));
        let mut service_removed = false;

        let result = uninstall_linux(
            &entry,
            &root.path().join("master"),
            &install_dir,
            &config_dir,
            || {
                service_removed = true;
                Ok(())
            },
        );

        assert!(result.is_err());
        assert!(!service_removed);
        assert_eq!(fs::read(install_dir.join("agent")).unwrap(), b"agent");
        assert_eq!(fs::read(config_dir.join("agent.toml")).unwrap(), b"config");
    }
}
