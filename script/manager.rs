use std::{
    ffi::OsString,
    io::{self, IsTerminal, Write},
    process::{Command, ExitCode},
};

#[cfg(not(windows))]
const LOADER: &str = include_str!("online.sh");
#[cfg(windows)]
const LOADER: &str = include_str!("online.ps1");

pub fn run(args: &[OsString]) -> ExitCode {
    if args.is_empty() {
        if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
            eprintln!("非终端环境请指定管理命令及组件");
            return ExitCode::from(2);
        }
        return menu();
    }
    match execute(args) {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("执行管理命令失败：{error}");
            ExitCode::FAILURE
        }
    }
}

fn execute(args: &[OsString]) -> io::Result<u8> {
    #[cfg(not(windows))]
    if args.len() == 2 && args[0] == "--interactive-admin" && args[1] == "master" {
        let status = Command::new("/bin/bash")
            .arg("-c")
            .arg(ADMIN_RESET)
            .status()?;
        return Ok(status
            .code()
            .and_then(|code| u8::try_from(code).ok())
            .unwrap_or(1));
    }
    #[cfg(not(windows))]
    let mut command = {
        let mut command = Command::new("/bin/bash");
        command.arg("-c").arg(LOADER).arg("pika").args(args);
        command
    };
    #[cfg(windows)]
    let mut command = {
        use std::os::windows::process::CommandExt;
        let args_json = serde_json::to_string(
            &args
                .iter()
                .map(|arg| arg.to_string_lossy())
                .collect::<Vec<_>>(),
        )
        .map_err(io::Error::other)?;
        let mut command = Command::new("powershell.exe");
        command
            .args([
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                LOADER.trim_start_matches('\u{feff}'),
            ])
            .env("PIKALOT_MANAGER_ARGS", args_json)
            .env_remove("PIKALOT_MANAGER_WAIT_PID")
            .env_remove("PIKALOT_MANAGER_PAUSE");
        // Windows 更新与卸载须等待正在执行菜单的程序退出。
        if matches!(
            args.first().and_then(|arg| arg.to_str()),
            Some("upgrade" | "uninstall")
        ) {
            command
                .creation_flags(0x0000_0010)
                .env("PIKALOT_MANAGER_WAIT_PID", std::process::id().to_string());
            if io::stdin().is_terminal() {
                command.env("PIKALOT_MANAGER_PAUSE", "1");
            }
            command.spawn()?;
            println!("已启动独立操作窗口，请在该窗口查看执行结果。");
            return Ok(0);
        }
        command
    };
    let status = command.status()?;
    Ok(status
        .code()
        .and_then(|code| u8::try_from(code).ok())
        .unwrap_or(1))
}

fn prompt(message: &str) -> io::Result<Option<String>> {
    print!("{message}");
    io::stdout().flush()?;
    let mut value = String::new();
    if io::stdin().read_line(&mut value)? == 0 {
        return Ok(None);
    }
    Ok(Some(value.trim().to_owned()))
}

#[cfg(not(windows))]
const ADMIN_RESET: &str = r#"
set -euo pipefail
if (( EUID != 0 )); then
    printf '%s\n' '请使用 root 权限运行此操作。' >&2
    exit 1
fi
printf '新管理员用户名（回车保持不变）: '
IFS= read -r username
printf '新密码（回车保持不变）: '
IFS= read -rs password
printf '\n'
if [[ -n "$password" ]]; then
    printf '再次输入新密码: '
    IFS= read -rs confirm
    printf '\n'
    if [[ "$password" != "$confirm" ]]; then
        printf '%s\n' '两次输入的密码不一致。' >&2
        exit 1
    fi
fi
if [[ -z "$username" && -z "$password" ]]; then
    printf '%s\n' '未修改账户。'
    exit 0
fi
args=(reset-admin --config /etc/pikalot/master.toml)
if [[ -n "$username" ]]; then args+=(--admin-user "$username"); fi
if [[ -n "$password" ]]; then args+=(--admin-password-stdin); fi
printf '%s' "$password" | runuser -u pikalot -- /opt/pikalot/master/pikalot-master "${args[@]}"
"#;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ServiceState {
    NotInstalled,
    Running,
    Stopped,
    Unknown,
}

impl ServiceState {
    fn label(self) -> &'static str {
        match self {
            Self::NotInstalled => "未安装",
            Self::Running => "运行中",
            Self::Stopped => "已停止",
            Self::Unknown => "状态未知",
        }
    }
}

#[cfg(not(windows))]
fn component_binary(component: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(format!("/opt/pikalot/{component}/pikalot-{component}"))
}

#[cfg(windows)]
fn component_binary(_component: &str) -> std::path::PathBuf {
    std::env::var_os("ProgramFiles")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Program Files"))
        .join("Pikalot Agent")
        .join("pikalot-agent.exe")
}

fn component_state(component: &str) -> ServiceState {
    if !component_binary(component).is_file() {
        return ServiceState::NotInstalled;
    }
    #[cfg(not(windows))]
    {
        let service = format!("pikalot-{component}");
        if !std::path::Path::new("/run/systemd/system").is_dir()
            && (std::path::Path::new("/etc/alpine-release").is_file()
                || std::path::Path::new("/sbin/openrc-run").is_file())
        {
            return match Command::new("rc-service")
                .args([&service, "status"])
                .output()
            {
                Ok(output) if output.status.success() => ServiceState::Running,
                Ok(output) if output.status.code() == Some(3) => ServiceState::Stopped,
                _ => ServiceState::Unknown,
            };
        }
        match Command::new("systemctl")
            .args(["is-active", &service])
            .output()
        {
            Ok(output) => match String::from_utf8_lossy(&output.stdout).trim() {
                "active" => ServiceState::Running,
                "inactive" | "failed" => ServiceState::Stopped,
                _ => ServiceState::Unknown,
            },
            Err(_) => ServiceState::Unknown,
        }
    }
    #[cfg(windows)]
    {
        match Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "(Get-Service -Name PikalotAgent -ErrorAction Stop).Status.ToString()",
            ])
            .output()
        {
            Ok(output) if output.status.success() => {
                match String::from_utf8_lossy(&output.stdout).trim() {
                    "Running" => ServiceState::Running,
                    "Stopped" => ServiceState::Stopped,
                    _ => ServiceState::Unknown,
                }
            }
            _ => ServiceState::Unknown,
        }
    }
}

fn component_version(component: &str) -> Option<String> {
    let result = Command::new(component_binary(component))
        .arg("--version")
        .output()
        .ok()?;
    if !result.status.success() {
        return None;
    }
    String::from_utf8_lossy(&result.stdout)
        .lines()
        .next()
        .map(str::to_owned)
}

fn actions(component: &str, state: ServiceState) -> Vec<(&'static str, &'static str)> {
    if state == ServiceState::NotInstalled {
        return vec![("安装", "--interactive-install")];
    }
    let mut entries = vec![("查看状态", "status")];
    if component == "agent" {
        entries.push(("查看当前配置", "config"));
    }
    if state != ServiceState::Running {
        entries.push(("启动服务", "start"));
    }
    if state != ServiceState::Stopped {
        entries.push(("停止服务", "stop"));
        entries.push(("重启服务", "restart"));
    }
    entries.extend([
        ("查看日志", "--interactive-logs"),
        ("查看 / 修改配置", "--interactive-config"),
    ]);
    if component == "master" {
        entries.push(("修改管理员账户 / 密码", "--interactive-admin"));
    }
    entries.extend([
        ("检查更新 / 升级", "upgrade"),
        ("重新安装", "--interactive-install"),
        ("卸载", "uninstall"),
    ]);
    entries
}

fn menu() -> ExitCode {
    #[cfg(not(windows))]
    let components = [("master", "主控"), ("agent", "节点端")];
    #[cfg(windows)]
    let components = [("agent", "节点端")];
    loop {
        println!("\n=== Pikalot 管理菜单 ===");
        let mut choices = Vec::new();
        for (component, label) in components {
            let state = component_state(component);
            println!("\n[{label} · {}]", state.label());
            if state != ServiceState::NotInstalled {
                if let Some(version) = component_version(component) {
                    println!("  {version}");
                }
            }
            for (name, action) in actions(component, state) {
                choices.push((action, component, label));
                println!("{:2}. {name}", choices.len());
            }
        }
        println!("\n 0. 退出");
        let choice = match prompt("请选择操作: ") {
            Ok(Some(choice)) => choice,
            Ok(None) => return ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("{error}");
                return ExitCode::FAILURE;
            }
        };
        if choice == "0" {
            return ExitCode::SUCCESS;
        }
        let Some(&(action, component, label)) = choice
            .parse::<usize>()
            .ok()
            .and_then(|choice| choice.checked_sub(1))
            .and_then(|index| choices.get(index))
        else {
            eprintln!("无效选项: {choice}");
            continue;
        };
        let mut args = vec![OsString::from(action), OsString::from(component)];
        if action == "uninstall" {
            match prompt(&format!("确认卸载{label}？[y/N]: ")) {
                Ok(Some(answer)) if matches!(answer.to_ascii_lowercase().as_str(), "y" | "yes") => {
                }
                Ok(_) => continue,
                Err(error) => {
                    eprintln!("{error}");
                    return ExitCode::FAILURE;
                }
            }
            args.push("--yes".into());
            match prompt("是否同时清除配置与数据？[y/N]: ") {
                Ok(Some(answer)) if matches!(answer.to_ascii_lowercase().as_str(), "y" | "yes") => {
                    args.push("--purge".into());
                }
                Ok(Some(_)) => {}
                Ok(None) => return ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("{error}");
                    return ExitCode::FAILURE;
                }
            }
        }
        match execute(&args) {
            Ok(code) if code != 0 => eprintln!("操作失败（退出码 {code}）"),
            Ok(_) if matches!(action, "upgrade" | "uninstall" | "--interactive-install") => {
                return ExitCode::SUCCESS;
            }
            Ok(_) => println!("操作结束。"),
            Err(error) => eprintln!("执行管理命令失败：{error}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_actions_follow_installation_and_service_state() {
        assert_eq!(
            actions("master", ServiceState::NotInstalled),
            vec![("安装", "--interactive-install")]
        );
        let running = actions("master", ServiceState::Running);
        assert!(!running.iter().any(|(_, action)| *action == "config"));
        assert!(!running.iter().any(|(_, action)| *action == "start"));
        assert!(running.iter().any(|(_, action)| *action == "stop"));
        assert!(running
            .iter()
            .any(|(_, action)| *action == "--interactive-admin"));
        let stopped = actions("agent", ServiceState::Stopped);
        assert_eq!(stopped[1], ("查看当前配置", "config"));
        assert!(stopped.iter().any(|(_, action)| *action == "start"));
        assert!(!stopped
            .iter()
            .any(|(_, action)| matches!(*action, "stop" | "restart" | "--interactive-admin")));
    }
}
