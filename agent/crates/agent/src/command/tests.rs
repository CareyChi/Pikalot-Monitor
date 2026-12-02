use super::*;
use std::{fs, path::Path};

fn request(command: &str) -> RunTask {
    RunTask {
        run_id: 17,
        command: command.into(),
    }
}

fn script(windows: &'static str, linux: &'static str) -> &'static str {
    if cfg!(windows) {
        windows
    } else {
        linux
    }
}

async fn run(command: &str) -> TaskResult {
    let (_stop, receiver) = watch::channel(false);
    timeout(
        Duration::from_secs(15),
        execute(
            request(command),
            receiver,
            Duration::from_secs(10),
            platform::start,
        ),
    )
    .await
    .expect("测试命令未结束")
}

#[test]
fn output_preserves_stdout_priority_with_one_combined_limit() {
    let mut capture = Capture::default();
    capture.append(&vec![b'e'; OUTPUT_LIMIT], true);
    capture.append(b"stdout", false);
    assert_eq!(capture.stdout.len() + capture.stderr.len(), OUTPUT_LIMIT);
    let (output, truncated) = capture.take(false);
    assert_eq!(&output[..6], b"stdout");
    assert!(output[6..].iter().all(|byte| *byte == b'e'));
    assert_eq!(output.len(), OUTPUT_LIMIT);
    assert!(truncated);

    let mut capture = Capture::default();
    capture.append(&vec![b'e'; OUTPUT_LIMIT + 1], true);
    capture.append(b"ok", false);
    assert_eq!(capture.take(true), (b"ok".to_vec(), false));
}

#[tokio::test]
async fn reports_exit_codes_and_appends_stderr_only_on_failure() {
    for (command, success, code, expected) in [
        (
            script(
                "echo stdout&echo stderr 1>&2&exit /b 0",
                "printf stdout; printf stderr >&2; exit 0",
            ),
            true,
            0,
            "stdout",
        ),
        (
            script(
                "echo stdout&echo stderr 1>&2&exit /b 7",
                "printf stdout; printf stderr >&2; exit 7",
            ),
            false,
            7,
            "stdoutstderr",
        ),
    ] {
        let result = run(command).await;
        assert_eq!(result.run_id, 17);
        assert_eq!(result.success, success, "{result:?}");
        assert_eq!(result.exit_code, Some(code));
        assert_eq!(result.error_code, None);
        assert_eq!(result.error, None);
        assert!(!result.truncated);
        assert_eq!(
            String::from_utf8(result.output)
                .unwrap()
                .split_whitespace()
                .collect::<String>(),
            expected
        );
    }
}

#[tokio::test]
async fn drains_both_streams_after_the_output_limit() {
    let result = run(script(
        "powershell -NoProfile -NonInteractive -Command \"[Console]::OpenStandardError().Write([Text.Encoding]::ASCII.GetBytes(('e' * 1049600)),0,1049600); [Console]::OpenStandardOutput().Write([Text.Encoding]::ASCII.GetBytes(('o' * 1049600)),0,1049600); exit 7\"",
        "head -c 1049600 /dev/zero >&2; head -c 1049600 /dev/zero; exit 7",
    ))
    .await;
    assert_eq!(result.exit_code, Some(7), "{result:?}");
    assert_eq!(result.error_code, None);
    assert!(result.truncated);
    assert_eq!(result.output.len(), OUTPUT_LIMIT);
    let expected = if cfg!(windows) { b'o' } else { 0 };
    assert!(result.output.iter().all(|byte| *byte == expected));

    let result = run(script(
        "powershell -NoProfile -NonInteractive -Command \"[Console]::OpenStandardError().Write([Text.Encoding]::ASCII.GetBytes(('e' * 1049600)),0,1049600); [Console]::Write('ok')\"",
        "head -c 1049600 /dev/zero >&2; printf ok",
    ))
    .await;
    assert!(result.success, "{result:?}");
    assert_eq!(result.output, b"ok");
    assert!(!result.truncated);
}

#[tokio::test]
async fn reports_original_start_error_without_running_a_shell() {
    let directory = tempfile::tempdir().unwrap();
    let missing = directory.path().join("missing-command-shell");
    let original = platform::start_with_shell(&missing, "echo fixture")
        .err()
        .unwrap()
        .to_string();
    let (_stop, receiver) = watch::channel(false);
    let result = execute(
        request("echo fixture"),
        receiver,
        Duration::from_secs(1),
        |command| platform::start_with_shell(&missing, command),
    )
    .await;
    assert!(!result.success);
    assert_eq!(result.exit_code, None);
    assert_eq!(
        result.error_code,
        Some(TaskErrorCode::TaskErrorFailed as i32)
    );
    assert_eq!(result.error.as_deref(), Some(original.as_str()));
    assert!(result.output.is_empty());
}

fn descendant_command(path: &Path, keep_running: bool) -> String {
    let path = path.to_str().unwrap().replace('\'', "''");
    if cfg!(windows) {
        let tail = if keep_running {
            "Start-Sleep -Seconds 60"
        } else {
            "exit 7"
        };
        format!(
            "powershell -NoProfile -NonInteractive -Command \"$child = Start-Process powershell -ArgumentList '-NoProfile','-NonInteractive','-Command','Start-Sleep -Seconds 60' -NoNewWindow -PassThru; [IO.File]::WriteAllText('{path}', $child.Id.ToString()); {tail}\""
        )
    } else {
        let tail = if keep_running { "wait" } else { "exit 7" };
        format!("sleep 60 & echo $! > '{path}'; {tail}")
    }
}

async fn descendant_pid(path: &Path) -> u32 {
    timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(pid) = fs::read_to_string(path) {
                if let Ok(pid) = pid.trim().parse() {
                    return pid;
                }
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("后代进程未就绪")
}

#[cfg(windows)]
fn alive(pid: u32) -> bool {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::{
        Foundation::{ERROR_INVALID_PARAMETER, WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
    };
    let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    if handle.is_null() {
        assert_eq!(
            io::Error::last_os_error().raw_os_error(),
            Some(ERROR_INVALID_PARAMETER as i32)
        );
        return false;
    }
    let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
    match unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) } {
        WAIT_TIMEOUT => true,
        WAIT_OBJECT_0 => false,
        _ => panic!("{}", io::Error::last_os_error()),
    }
}

#[cfg(target_os = "linux")]
fn alive(pid: u32) -> bool {
    fs::read_to_string(format!("/proc/{pid}/stat"))
        .is_ok_and(|stat| stat[stat.rfind(')').unwrap() + 2..].chars().next() != Some('Z'))
}

#[tokio::test]
async fn timeout_and_shutdown_kill_descendants() {
    for shutdown in [false, true] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("child.pid");
        let command = descendant_command(&path, true);
        let (stop, receiver) = watch::channel(false);
        let running = tokio::spawn(execute(
            request(&command),
            receiver,
            Duration::from_secs(6),
            platform::start,
        ));
        let pid = descendant_pid(&path).await;
        assert!(alive(pid));
        if shutdown {
            stop.send(true).unwrap();
        }
        let result = timeout(Duration::from_secs(10), running)
            .await
            .unwrap()
            .unwrap();
        assert!(!result.success);
        assert_eq!(result.exit_code, None);
        assert_eq!(
            result.error_code,
            Some(if shutdown {
                TaskErrorCode::TaskErrorFailed
            } else {
                TaskErrorCode::TaskErrorTimeout
            } as i32)
        );
        assert!(!result.error.unwrap().is_empty());
        assert!(!alive(pid), "后代进程仍存活：{pid}");
    }
}

#[tokio::test]
async fn normal_shell_exit_cleans_up_background_descendants() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("child.pid");
    let result = run(&descendant_command(&path, false)).await;
    assert_eq!(result.exit_code, Some(7), "{result:?}");
    assert_eq!(result.error_code, None);
    let pid = descendant_pid(&path).await;
    assert!(!alive(pid), "后台进程仍存活：{pid}");
}

#[tokio::test]
async fn stopped_before_first_poll_does_not_start_a_process() {
    let (stop, receiver) = watch::channel(false);
    let started = std::cell::Cell::new(false);
    let execution = execute(
        request("echo must-not-run"),
        receiver,
        Duration::from_secs(1),
        |_| {
            started.set(true);
            Err(io::Error::other("must not be called"))
        },
    );
    stop.send(true).unwrap();
    let result = execution.await;
    assert!(!started.get());
    assert!(!result.success);
    assert_eq!(result.exit_code, None);
    assert_eq!(
        result.error_code,
        Some(TaskErrorCode::TaskErrorFailed as i32)
    );
    assert_eq!(result.error.as_deref(), Some("节点正在退出"));
    assert!(result.output.is_empty());
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn signal_termination_reports_failed_without_an_exit_code() {
    let result = run("printf stdout; printf stderr >&2; kill -TERM $$").await;
    assert!(!result.success);
    assert_eq!(result.exit_code, None);
    assert_eq!(
        result.error_code,
        Some(TaskErrorCode::TaskErrorFailed as i32)
    );
    assert!(!result.error.unwrap().is_empty());
    assert_eq!(result.output, b"stdoutstderr");
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn detached_descendant_cannot_hold_output_cleanup_open() {
    struct Detached(u32);
    impl Drop for Detached {
        fn drop(&mut self) {
            unsafe { libc::kill(-(self.0 as libc::pid_t), libc::SIGKILL) };
        }
    }

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("detached.pid");
    let path_arg = path.to_str().unwrap();
    let command = format!(
        "setsid sh -c 'echo $$ > \"{path_arg}\"; exec sleep 60' & while [ ! -s '{path_arg}' ]; do sleep 0.01; done; printf done; exit 7"
    );
    let (_stop, receiver) = watch::channel(false);
    let execution = tokio::spawn(execute(
        request(&command),
        receiver,
        Duration::from_secs(10),
        platform::start,
    ));
    let pid = descendant_pid(&path).await;
    let child = Detached(pid);
    assert!(alive(pid));
    let result = timeout(Duration::from_secs(2), execution).await;
    let still_alive = alive(pid);
    drop(child);
    timeout(Duration::from_secs(2), async {
        while alive(pid) {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("临时脱组进程未退出");
    let result = result.expect("脱组进程阻塞了输出收尾").unwrap();
    assert!(still_alive, "测试后代未保持打开的输出管道");
    assert_eq!(result.exit_code, Some(7), "{result:?}");
    assert_eq!(result.error_code, None);
    assert_eq!(result.output, b"done");
}
