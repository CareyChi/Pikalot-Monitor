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

const ACTIONS: [(&str, &str); 9] = [
    ("安装", "--interactive-install"),
    ("更新", "upgrade"),
    ("卸载", "uninstall"),
    ("启动", "start"),
    ("停止", "stop"),
    ("重启", "restart"),
    ("查看状态", "status"),
    ("查看日志", "--interactive-logs"),
    ("查看/修改配置", "--interactive-config"),
];

fn selection(choice: usize, components: &[(&str, &str)]) -> Option<(&'static str, usize)> {
    let index = choice.checked_sub(1)?;
    components.get(index / ACTIONS.len())?;
    Some((ACTIONS[index % ACTIONS.len()].1, index / ACTIONS.len()))
}

fn menu() -> ExitCode {
    #[cfg(not(windows))]
    let components = [("master", "主控"), ("agent", "节点端")];
    #[cfg(windows)]
    let components = [("agent", "节点端")];
    loop {
        println!("\n=== Pikalot 管理菜单 ===");
        for (index, (_, label)) in components.iter().enumerate() {
            println!("[{label}]");
            for (i, (name, _)) in ACTIONS.iter().enumerate() {
                println!("{:2}. {name}{label}", index * ACTIONS.len() + i + 1);
            }
        }
        println!(" 0. 退出");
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
        let Some((action, component)) = choice
            .parse::<usize>()
            .ok()
            .and_then(|choice| selection(choice, &components))
        else {
            eprintln!("无效选项: {choice}");
            continue;
        };
        let (component, label) = components[component];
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
            Ok(code) => {
                if code != 0 {
                    eprintln!("操作失败（退出码 {code}）");
                }
                if matches!(action, "upgrade" | "uninstall") {
                    return ExitCode::from(code);
                }
            }
            Err(error) => eprintln!("执行管理命令失败：{error}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_actions_keep_component_order() {
        let components = [("master", "主控"), ("agent", "节点端")];
        assert_eq!(
            selection(1, &components),
            Some(("--interactive-install", 0))
        );
        assert_eq!(selection(9, &components), Some(("--interactive-config", 0)));
        assert_eq!(
            selection(10, &components),
            Some(("--interactive-install", 1))
        );
        assert_eq!(selection(12, &components), Some(("uninstall", 1)));
        assert_eq!(selection(0, &components), None);
        assert_eq!(selection(19, &components), None);
    }
}
