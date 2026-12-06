use std::{ffi::OsString, process::ExitCode};

use pikalot_agent::{run, run_uninstall_apply, run_update_apply, version_line, Agent, Config};
use tracing_subscriber::{filter::dynamic_filter_fn, prelude::*};

#[path = "../../../../script/manager.rs"]
mod manager;

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();

    if args.len() == 1 && args[0] == "--version" {
        println!("{}", version_line());
        return ExitCode::SUCCESS;
    }

    match args.first().and_then(|arg| arg.to_str()) {
        Some("manage") => return manager::run(&args[1..]),
        Some("update-apply") => {
            if let Err(error) = run_update_apply(args.into_iter().skip(1)) {
                eprintln!("节点端更新应用失败：{error}");
                return ExitCode::FAILURE;
            }
            return ExitCode::SUCCESS;
        }
        Some("uninstall-apply") => {
            if let Err(error) = run_uninstall_apply(args.into_iter().skip(1)) {
                eprintln!("节点端卸载执行失败：{error}");
                return ExitCode::FAILURE;
            }
            return ExitCode::SUCCESS;
        }
        #[cfg(windows)]
        Some("service") => {
            if args.len() > 1 {
                eprintln!("service 子命令不接受额外参数");
                return ExitCode::FAILURE;
            }
            if let Err(error) = pikalot_agent::run_service() {
                eprintln!("Windows 服务启动失败：{error}");
                return ExitCode::FAILURE;
            }
            return ExitCode::SUCCESS;
        }
        _ => {}
    }

    let config = match Config::load(args) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("节点端启动失败：{error}");
            return ExitCode::FAILURE;
        }
    };
    let filter = config.log_filter();
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                .with_writer(std::io::stderr)
                .with_filter(dynamic_filter_fn(move |metadata, _| filter(metadata))),
        )
        .init();

    #[cfg(target_os = "linux")]
    pikalot_agent::manager_entry::ensure_system_entry();

    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("初始化异步运行时失败：{error}");
            return ExitCode::FAILURE;
        }
    };
    runtime.block_on(run(config, Agent::default()));
    ExitCode::SUCCESS
}
