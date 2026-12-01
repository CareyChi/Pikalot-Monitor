use pikalot_protocol::{
    envelope::Payload, ConfigData, ConfigErrorCode, ConfigSetResult, NodeConfig, OpenStream,
    ProbeResult, ProbeTask, ProbeType, StreamError, StreamErrorCode, StreamKind, TaskErrorCode,
    TaskResult, UninstallResult, UninstallStatus, UpdateResult, UpdateStatus,
};
use tokio_tungstenite::tungstenite::http::Uri;

use crate::config::endpoint;

pub(crate) fn invalid_result(payload: &Payload) -> Option<Payload> {
    let error = invalid_reason(payload)?;
    Some(match payload {
        Payload::UpdateAgent(request) => Payload::UpdateResult(UpdateResult {
            version: request.version.clone(),
            status: UpdateStatus::DownloadFailed as i32,
            error,
        }),
        Payload::Uninstall(request) => Payload::UninstallResult(UninstallResult {
            request_id: request.request_id,
            status: UninstallStatus::Failed as i32,
            error,
        }),
        Payload::ProbeTask(request) => Payload::ProbeResult(ProbeResult {
            task_id: request.task_id,
            service_id: request.service_id,
            error,
            ..Default::default()
        }),
        Payload::RunTask(request) => Payload::TaskResult(TaskResult {
            run_id: request.run_id,
            error_code: Some(TaskErrorCode::TaskErrorFailed as i32),
            error: Some(error),
            ..Default::default()
        }),
        Payload::ConfigGet(request) => Payload::ConfigData(ConfigData {
            request_id: request.request_id,
            config: None,
            error_code: Some(ConfigErrorCode::ConfigErrorFailed as i32),
            error: Some(error),
        }),
        Payload::ConfigSet(request) => Payload::ConfigSetResult(ConfigSetResult {
            request_id: request.request_id,
            success: false,
            error,
        }),
        Payload::OpenStream(request) => Payload::StreamError(StreamError {
            token: request.token.clone(),
            code: StreamErrorCode::StreamErrorFailed as i32,
            detail: error,
        }),
        _ => unreachable!("仅校验下行指令"),
    })
}

fn invalid_reason(payload: &Payload) -> Option<String> {
    let error = match payload {
        Payload::UpdateAgent(request) if request.version.is_empty() => "更新版本不能为空",
        Payload::Uninstall(request) if !valid_id(request.request_id) => "卸载请求 ID 无效",
        Payload::RunTask(request) if !valid_id(request.run_id) || request.command.is_empty() => {
            "任务运行 ID 无效或命令为空"
        }
        Payload::ConfigGet(request) if !valid_id(request.request_id) => "配置读取请求 ID 无效",
        Payload::ConfigSet(request) => {
            if !valid_id(request.request_id) {
                "配置写入请求 ID 无效"
            } else if !request.config.as_ref().is_some_and(|config| {
                (1..=4).contains(&config.report_interval_secs) && config.ip_report_period_secs >= 30
            }) {
                "配置缺失、上报间隔超出 1–4 秒或 IP 上报周期少于 30 秒"
            } else {
                return None;
            }
        }
        Payload::ProbeTask(request) if !valid_probe(request) => "监测 ID、类型、目标或包长无效",
        Payload::OpenStream(request) if !valid_stream(request) => "数据连接令牌、类型或参数无效",
        _ => return None,
    };
    Some(error.into())
}

fn valid_id(id: u64) -> bool {
    (1..=i64::MAX as u64).contains(&id)
}

fn valid_probe(request: &ProbeTask) -> bool {
    if !valid_id(request.task_id) || !valid_id(request.service_id) {
        return false;
    }
    let target = &request.target;
    let target_valid = match ProbeType::try_from(request.r#type) {
        Ok(ProbeType::Http) => target.parse::<Uri>().is_ok_and(|url| {
            matches!(url.scheme_str(), Some("http" | "https")) && url.host().is_some()
        }),
        Ok(ProbeType::Icmp) => !target.is_empty(),
        Ok(ProbeType::Tcp) => endpoint(target, false).is_ok(),
        _ => false,
    };
    target_valid
        && if request.large_packet {
            request.r#type == ProbeType::Tcp as i32
                && request
                    .packet_size
                    .is_some_and(|size| (40..=1400).contains(&size))
        } else {
            request.packet_size.is_none()
        }
}

fn valid_stream(request: &OpenStream) -> bool {
    if request.token.is_empty()
        || !request
            .token
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return false;
    }
    match StreamKind::try_from(request.kind) {
        Ok(StreamKind::Terminal) => {
            request.cols.is_some_and(|cols| cols > 0)
                && request.rows.is_some_and(|rows| rows > 0)
                && request.local_address.is_none()
        }
        Ok(StreamKind::File) => {
            request.cols.is_none() && request.rows.is_none() && request.local_address.is_none()
        }
        Ok(StreamKind::Nat) => {
            request.cols.is_none()
                && request.rows.is_none()
                && request
                    .local_address
                    .as_deref()
                    .is_some_and(|address| endpoint(address, false).is_ok())
        }
        _ => false,
    }
}

pub(crate) fn disabled_result(payload: &Payload, config: &NodeConfig) -> Option<Payload> {
    let error = "已禁用";
    Some(match payload {
        Payload::ProbeTask(request) if config.disable_probe => Payload::ProbeResult(ProbeResult {
            task_id: request.task_id,
            service_id: request.service_id,
            error: error.into(),
            ..Default::default()
        }),
        Payload::RunTask(request) if config.disable_command_execute => {
            Payload::TaskResult(TaskResult {
                run_id: request.run_id,
                error_code: Some(TaskErrorCode::TaskErrorDisabled as i32),
                error: Some(error.into()),
                ..Default::default()
            })
        }
        Payload::OpenStream(request)
            if match StreamKind::try_from(request.kind) {
                Ok(StreamKind::Terminal | StreamKind::File) => config.disable_command_execute,
                Ok(StreamKind::Nat) => config.disable_nat,
                _ => false,
            } =>
        {
            Payload::StreamError(StreamError {
                token: request.token.clone(),
                code: StreamErrorCode::StreamErrorDisabled as i32,
                detail: error.into(),
            })
        }
        _ => return None,
    })
}
