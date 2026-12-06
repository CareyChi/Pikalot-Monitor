use std::{
    collections::BTreeMap,
    env,
    error::Error,
    ffi::OsString,
    fs,
    io::{self, Write},
    net::Ipv6Addr,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

use pikalot_protocol::{NodeConfig, UpdatePolicy};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub type AgentError = Box<dyn Error + Send + Sync>;

#[derive(Deserialize, Serialize)]
#[serde(default = "Config::defaults")]
pub struct Config {
    #[serde(skip)]
    path: PathBuf,
    #[serde(skip)]
    log_debug: Arc<AtomicBool>,
    pub server: String,
    pub tls: bool,
    pub insecure_tls: bool,
    secret: String,
    uuid: Option<String>,
    pub channel: String,
    pub github_mirrors: Vec<String>,
    pub report_interval_secs: u32,
    pub ip_report_period_secs: u32,
    pub disk_allowlist: Vec<String>,
    pub nic_allowlist: BTreeMap<String, bool>,
    pub temperature: bool,
    pub skip_connection_count: bool,
    pub skip_process_count: bool,
    pub debug: bool,
    pub use_ipv6_country_code: bool,
    pub auto_update_period_mins: u32,
    pub disable_auto_update: bool,
    pub disable_command_execute: bool,
    pub disable_force_update: bool,
    pub disable_probe: bool,
    pub disable_remote_uninstall: bool,
}

impl Config {
    pub(crate) fn defaults() -> Self {
        Self {
            path: PathBuf::new(),
            log_debug: Arc::default(),
            server: String::new(),
            tls: false,
            insecure_tls: false,
            secret: String::new(),
            uuid: None,
            channel: "stable".into(),
            github_mirrors: Vec::new(),
            report_interval_secs: 3,
            ip_report_period_secs: 1800,
            disk_allowlist: Vec::new(),
            nic_allowlist: BTreeMap::new(),
            temperature: false,
            skip_connection_count: false,
            skip_process_count: false,
            debug: false,
            use_ipv6_country_code: false,
            auto_update_period_mins: 0,
            disable_auto_update: false,
            disable_command_execute: false,
            disable_force_update: false,
            disable_probe: false,
            disable_remote_uninstall: false,
        }
    }
    pub fn load(args: impl IntoIterator<Item = OsString>) -> Result<Self, AgentError> {
        #[cfg(target_os = "linux")]
        let path = PathBuf::from("/etc/pikalot/agent.toml");
        #[cfg(windows)]
        let path = PathBuf::from(env::var_os("ProgramData").ok_or("缺少 ProgramData")?)
            .join("Pikalot Agent")
            .join("agent.toml");

        Self::load_at(&path, args, env::var("PIKALOT_AGENT_SECRET"))
    }

    pub(crate) fn load_at(
        path: &Path,
        args: impl IntoIterator<Item = OsString>,
        secret_env: Result<String, env::VarError>,
    ) -> Result<Self, AgentError> {
        let source = match fs::read_to_string(path) {
            Ok(text) => Some(text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        let mut config: Self = match &source {
            Some(content) => toml::from_str(content).map_err(redact_toml_error)?,
            None => Self::defaults(),
        };
        config.path = path.to_owned();
        let configured_uuid = config.uuid.clone();
        let mut args = args.into_iter();
        let mut secret_file = None;
        while let Some(arg) = args.next() {
            let mut value = || args.next().ok_or("启动参数缺少值");
            let mut string = || value()?.into_string().map_err(|_| "启动参数须为 UTF-8");
            match arg.to_str() {
                Some("--server") => config.server = string()?,
                Some("--tls") => config.tls = true,
                Some("--secret-file") => secret_file = Some(PathBuf::from(value()?)),
                Some("--uuid") => config.uuid = Some(string()?),
                Some("--channel") => config.channel = string()?,
                Some("--nic") => {
                    config.nic_allowlist = string()?
                        .split(',')
                        .map(|name| (name.into(), true))
                        .collect();
                }
                Some("--disable-auto-update") => config.disable_auto_update = true,
                Some("--disable-command-execute") => config.disable_command_execute = true,
                Some("--disable-force-update") => config.disable_force_update = true,
                Some("--disable-probe") => config.disable_probe = true,
                Some("--disable-remote-uninstall") => config.disable_remote_uninstall = true,
                _ => return Err("未知节点端启动参数".into()),
            }
        }
        match (secret_file, secret_env) {
            (Some(path), _) => {
                config.secret = fs::read_to_string(path)?
                    .trim_end_matches(['\r', '\n'])
                    .into()
            }
            (None, Ok(secret)) => config.secret = secret,
            (None, Err(env::VarError::NotPresent)) => {}
            (None, Err(env::VarError::NotUnicode(_))) => {
                return Err("PIKALOT_AGENT_SECRET 须为 UTF-8".into());
            }
        }

        endpoint(&config.server, config.tls)?;
        if config.secret.is_empty() {
            return Err("缺少连接密钥 secret".into());
        }
        if !matches!(config.channel.as_str(), "stable" | "dev") {
            return Err("channel 须为 stable 或 dev".into());
        }
        if !(1..=4).contains(&config.report_interval_secs) || config.ip_report_period_secs < 30 {
            return Err("上报间隔须为 1–4 秒，IP 上报周期须至少为 30 秒".into());
        }
        if let Some(uuid) = &config.uuid {
            if uuid.len() != 36 || Uuid::try_parse(uuid).is_err() {
                return Err("uuid 须为标准 UUID 字符串".into());
            }
        } else {
            config.uuid = Some(Uuid::new_v4().to_string());
        }

        match &source {
            None => write_config(path, &toml::to_string(&config)?, false)?,
            Some(content) if configured_uuid.is_none() => {
                write_config(
                    path,
                    &format!("uuid = \"{}\"\n{content}", config.uuid()),
                    false,
                )?;
            }
            Some(_) => {}
        }
        config.log_debug.store(config.debug, Ordering::Relaxed);
        Ok(config)
    }

    pub fn uuid(&self) -> &str {
        self.uuid.as_deref().expect("配置读取已设置 UUID")
    }

    pub(crate) fn secret(&self) -> &str {
        &self.secret
    }

    /// 返回随下发配置变化的日志过滤条件。
    pub fn log_filter(&self) -> impl Fn(&tracing::Metadata<'_>) -> bool + Send + Sync + 'static {
        log_filter(Arc::clone(&self.log_debug))
    }

    pub(crate) fn apply_update_policy(&mut self, policy: &UpdatePolicy) -> Result<(), AgentError> {
        if !matches!(policy.channel.as_str(), "stable" | "dev") {
            return Err("节点更新通道无效".into());
        }
        let mirrors = crate::github::normalize_mirrors(policy.github_mirrors.clone())?;
        self.edit_document(true, |document| {
            let current: Config = toml::Value::Table(document.clone())
                .try_into()
                .map_err(redact_toml_error)?;
            if !document.contains_key("channel") || current.channel != policy.channel {
                document.insert("channel".into(), policy.channel.clone().into());
            }
            if !document.contains_key("github_mirrors") || current.github_mirrors != mirrors {
                document.insert("github_mirrors".into(), toml::Value::try_from(&mirrors)?);
            }
            if let Some(automatic) = policy.automatic {
                if !document.contains_key("disable_auto_update")
                    || current.disable_auto_update == automatic
                {
                    document.insert("disable_auto_update".into(), (!automatic).into());
                }
            }
            Ok(())
        })?;
        self.channel = policy.channel.clone();
        self.github_mirrors = mirrors;
        if let Some(automatic) = policy.automatic {
            self.disable_auto_update = !automatic;
        }
        Ok(())
    }

    pub(crate) fn masked_text(&self) -> Result<String, AgentError> {
        Ok(mask_toml(&fs::read_to_string(&self.path)?))
    }

    pub(crate) fn read_node_config(&self) -> Result<NodeConfig, AgentError> {
        self.read_document()?;
        Ok(self.node_config())
    }

    fn read_document(&self) -> Result<toml::Table, AgentError> {
        let source = fs::read_to_string(&self.path)?;
        toml::from_str(&source).map_err(redact_toml_error)
    }

    // 下行写入由控制连接串行调用，且每次从磁盘读取最新内容。
    fn edit_document(
        &mut self,
        skip_unchanged: bool,
        edit: impl FnOnce(&mut toml::Table) -> Result<(), AgentError>,
    ) -> Result<(), AgentError> {
        let mut document = self.read_document()?;
        let original = document.clone();
        edit(&mut document)?;
        if !skip_unchanged || document != original {
            write_config(&self.path, &toml::to_string(&document)?, true)?;
        }
        Ok(())
    }

    pub(crate) fn switch_endpoint(&mut self, server: String, tls: bool) -> Result<(), AgentError> {
        self.edit_document(false, |document| {
            document.insert("server".into(), server.clone().into());
            document.insert("tls".into(), tls.into());
            Ok(())
        })?;
        self.server = server;
        self.tls = tls;
        Ok(())
    }
}

fn mask_toml(source: &str) -> String {
    let mut output = String::new();
    for line in source.split_terminator('\n') {
        let indent_len = line.len()
            - line
                .trim_start_matches(|c: char| c.is_ascii_whitespace())
                .len();
        let rest = &line[indent_len..];
        let key_len = rest
            .bytes()
            .take_while(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
            .count();
        let key = &rest[..key_len];
        let after_key = rest[key_len..].trim_start_matches(|c: char| c.is_ascii_whitespace());
        let lower = key.to_ascii_lowercase();
        if !key.is_empty()
            && after_key.starts_with('=')
            && ["secret", "password", "token"]
                .iter()
                .any(|part| lower.contains(part))
        {
            output.push_str(&line[..indent_len]);
            output.push_str(key);
            output.push_str(" = \"******\"");
        } else {
            output.push_str(line);
        }
        output.push('\n');
    }
    output
}

fn log_filter(debug: Arc<AtomicBool>) -> impl Fn(&tracing::Metadata<'_>) -> bool {
    move |metadata| {
        let target = metadata.target();
        let level = if debug.load(Ordering::Relaxed) {
            tracing::Level::DEBUG
        } else {
            tracing::Level::INFO
        };
        (target == "pikalot_agent" || target.starts_with("pikalot_agent::"))
            && *metadata.level() <= level
    }
}

macro_rules! node_config_fields {
    ($($field:ident),+ $(,)?) => {
        impl Config {
            pub(crate) fn node_config(&self) -> NodeConfig {
                NodeConfig {
                    $($field: self.$field,)+
                    disk_allowlist: self.disk_allowlist.clone(),
                    nic_allowlist: self.nic_allowlist.clone().into_iter().collect(),
                }
            }

            pub(crate) fn set_node_config(&mut self, config: NodeConfig) -> Result<(), AgentError> {
                let nics: BTreeMap<_, _> = config.nic_allowlist.into_iter().collect();
                self.edit_document(false, |document| {
                    $(document.insert(stringify!($field).into(), toml::Value::try_from(&config.$field)?);)+
                    document.insert("disk_allowlist".into(), toml::Value::try_from(&config.disk_allowlist)?);
                    document.insert("nic_allowlist".into(), toml::Value::try_from(&nics)?);
                    Ok(())
                })?;
                $(self.$field = config.$field;)+
                self.disk_allowlist = config.disk_allowlist;
                self.nic_allowlist = nics;
                self.log_debug.store(self.debug, Ordering::Relaxed);
                Ok(())
            }
        }
    };
}

node_config_fields!(
    report_interval_secs,
    ip_report_period_secs,
    disable_auto_update,
    disable_command_execute,
    disable_force_update,
    disable_probe,
    disable_remote_uninstall,
    temperature,
    skip_connection_count,
    skip_process_count,
    debug,
);

fn redact_toml_error(error: toml::de::Error) -> AgentError {
    // 解析错误可引用密钥所在行或非法字段值，只报告位置。
    match error.span() {
        Some(span) => format!("节点配置 TOML 无效（字节 {}）", span.start).into(),
        None => "节点配置 TOML 无效".into(),
    }
}

pub(crate) fn endpoint(server: &str, tls: bool) -> Result<String, AgentError> {
    let invalid = "对接地址须为域名、IPv4 或带方括号的 IPv6，并包含 1–65535 的十进制端口";
    let (host, port) = server.rsplit_once(':').ok_or(invalid)?;
    if !port.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid.into());
    }
    let port: u16 = port.parse().ok().filter(|port| *port != 0).ok_or(invalid)?;
    if let Some(ip) = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
    {
        ip.parse::<Ipv6Addr>().map_err(|_| invalid)?;
    } else if !host
        .strip_suffix('.')
        .unwrap_or(host)
        .split('.')
        .all(|label| {
            (1..=63).contains(&label.len())
                && label.as_bytes()[0].is_ascii_alphanumeric()
                && label.as_bytes()[label.len() - 1].is_ascii_alphanumeric()
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
    {
        return Err(invalid.into());
    }
    let scheme = if tls { "wss" } else { "ws" };
    Ok(format!("{scheme}://{host}:{port}/agent/v1/ws"))
}

fn write_config(path: &Path, content: &str, _preserve_acl: bool) -> Result<(), AgentError> {
    let parent = path.parent().expect("配置文件有父目录");
    fs::create_dir_all(parent)?;
    let mut file = tempfile::Builder::new()
        .prefix(".agent-")
        .tempfile_in(parent)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.as_file()
            .set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(windows)]
    if _preserve_acl {
        copy_windows_acl(path, file.path())?;
    } else {
        protect_windows_file(file.path())?;
    }
    file.write_all(content.as_bytes())?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|error| error.error)?;
    Ok(())
}

#[cfg(windows)]
fn copy_windows_acl(source: &Path, target: &Path) -> io::Result<()> {
    use std::{os::windows::ffi::OsStrExt, ptr::null_mut};
    use windows_sys::Win32::{
        Foundation::{LocalFree, ERROR_SUCCESS},
        Security::{
            Authorization::{GetNamedSecurityInfoW, SetNamedSecurityInfoW, SE_FILE_OBJECT},
            DACL_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
        },
    };

    let source: Vec<u16> = source.as_os_str().encode_wide().chain([0]).collect();
    let target: Vec<u16> = target.as_os_str().encode_wide().chain([0]).collect();
    let mut descriptor = null_mut();
    let mut dacl = null_mut();
    // 沿用现有配置的访问权限，替换文件写入密钥前先设置访问控制。
    unsafe {
        let status = GetNamedSecurityInfoW(
            source.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            &mut dacl,
            null_mut(),
            &mut descriptor,
        );
        if status != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        let status = SetNamedSecurityInfoW(
            target.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            dacl,
            null_mut(),
        );
        LocalFree(descriptor);
        if status != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        Ok(())
    }
}

#[cfg(windows)]
fn protect_windows_file(path: &Path) -> io::Result<()> {
    use std::{os::windows::ffi::OsStrExt, ptr::null_mut};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::{
            Authorization::{
                ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
            },
            SetFileSecurityW, DACL_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
        },
    };

    let sddl: Vec<u16> = "D:P(A;;FA;;;SY)(A;;FA;;;BA)\0".encode_utf16().collect();
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut descriptor = null_mut();
    // 两个字符串均以 NUL 结尾，描述符由 LocalFree 释放。
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let result = if SetFileSecurityW(
            path.as_ptr(),
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            descriptor,
        ) == 0
        {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        };
        LocalFree(descriptor);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UUID: &str = "12345678-1234-4123-8123-123456789abc";

    #[test]
    fn update_policy_writes_missing_keys_with_default_values() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::defaults();
        config.path = dir.path().join("agent.toml");
        fs::write(&config.path, "debug = true\n").unwrap();
        let policy = UpdatePolicy {
            channel: "stable".into(),
            github_mirrors: Vec::new(),
            automatic: Some(true),
        };

        config.apply_update_policy(&policy).unwrap();
        let document = config.read_document().unwrap();
        assert_eq!(document["channel"].as_str(), Some("stable"));
        assert!(document["github_mirrors"].as_array().unwrap().is_empty());
        assert_eq!(document["disable_auto_update"].as_bool(), Some(false));
        assert_eq!(document["debug"].as_bool(), Some(true));

        let original = fs::read_to_string(&config.path).unwrap() + "# 保留注释\n";
        fs::write(&config.path, &original).unwrap();
        config.apply_update_policy(&policy).unwrap();
        assert_eq!(fs::read_to_string(&config.path).unwrap(), original);
    }

    #[test]
    fn update_policy_is_written_without_unnecessary_rewrites() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::defaults();
        config.path = dir.path().join("agent.toml");
        fs::write(
            &config.path,
            "channel = 'stable'\ndisable_auto_update = true\n",
        )
        .unwrap();
        config.disable_auto_update = true;
        let mut policy = UpdatePolicy {
            channel: "dev".into(),
            github_mirrors: vec!["https://mirror.example.com/".into()],
            automatic: Some(true),
        };
        config.apply_update_policy(&policy).unwrap();
        let document = config.read_document().unwrap();
        assert_eq!(document["channel"].as_str(), Some("dev"));
        assert_eq!(document["disable_auto_update"].as_bool(), Some(false));
        assert_eq!(
            document["github_mirrors"].as_array().unwrap()[0].as_str(),
            Some("https://mirror.example.com/")
        );
        assert_eq!(config.channel, "dev");
        assert_eq!(config.github_mirrors, policy.github_mirrors);
        assert!(!config.disable_auto_update);
        assert!(!dir.path().join("update-policy").exists());
        let original = fs::read_to_string(&config.path).unwrap() + "# 保留注释\n";
        fs::write(&config.path, &original).unwrap();
        config.apply_update_policy(&policy).unwrap();
        assert_eq!(fs::read_to_string(&config.path).unwrap(), original);
        policy.automatic = None;
        policy.channel = "stable".into();
        config.apply_update_policy(&policy).unwrap();
        assert!(!config.disable_auto_update);
        assert_eq!(
            config.read_document().unwrap()["disable_auto_update"].as_bool(),
            Some(false)
        );
        policy.channel = "invalid".into();
        assert!(config.apply_update_policy(&policy).is_err());
    }

    #[test]
    fn masks_sensitive_keys_like_management_script() {
        assert_eq!(
            mask_toml("  Secret_key='x' # comment\nPASSWORD = 1\ntoken.value = 'a'\nnormal = 'keep'\n# token = 'comment'\nlast = 1"),
            "  Secret_key = \"******\"\nPASSWORD = \"******\"\ntoken.value = \"******\"\nnormal = 'keep'\n# token = 'comment'\nlast = 1\n"
        );
    }

    #[test]
    fn config_and_documented_arguments_supply_registration() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agent.toml");
        let secret = dir.path().join("secret");
        fs::write(
            &path,
            format!("server = 'example.com:80'\nuuid = '{UUID}'\n"),
        )
        .unwrap();
        fs::write(&secret, "fixture-secret\r\n").unwrap();
        let config = Config::load_at(
            &path,
            [
                "--server".into(),
                "EXAMPLE.com:00443".into(),
                "--tls".into(),
                "--secret-file".into(),
                secret.into_os_string(),
                "--nic".into(),
                "eth0,eth1".into(),
                "--disable-force-update".into(),
            ],
            Err(env::VarError::NotPresent),
        )
        .unwrap();
        assert_eq!(config.uuid(), UUID);
        assert_eq!(config.secret(), "fixture-secret");
        assert_eq!(config.server, "EXAMPLE.com:00443");
        assert!(config.tls && config.disable_force_update);
        assert!(!config.insecure_tls && !config.disable_remote_uninstall && !config.debug);
        assert_eq!(config.report_interval_secs, 3);
        assert_eq!(config.ip_report_period_secs, 1800);
        assert_eq!(config.channel, "stable");
        assert_eq!(
            config.nic_allowlist,
            BTreeMap::from([("eth0".into(), true), ("eth1".into(), true)])
        );
    }

    #[test]
    fn invalid_registration_is_rejected_before_writing_config() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agent.toml");
        let original = "server = 'example.com:80'\nsecret = 'fixture-secret'\n";
        fs::write(&path, original).unwrap();
        let invalid_uuid = ["--uuid".into(), "12345678123441238123123456789abc".into()];
        let result = Config::load_at(&path, invalid_uuid, Err(env::VarError::NotPresent));
        assert!(matches!(result, Err(error) if error.to_string().contains("uuid")));
        assert_eq!(fs::read_to_string(path).unwrap(), original);
        for invalid in [
            "https://example.com:443",
            "example.com:0",
            "example.com:+1",
            "a@b:443",
            "2001:db8::1:443",
            "[2001:db8::1]:65536",
        ] {
            assert!(endpoint(invalid, false).is_err(), "{invalid}");
        }
        assert_eq!(
            endpoint("[2001:db8::1]:00443", true).unwrap(),
            "wss://[2001:db8::1]:443/agent/v1/ws"
        );
    }

    #[test]
    fn removed_nat_argument_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agent.toml");
        let result = Config::load_at(
            &path,
            ["--disable-nat".into()],
            Err(env::VarError::NotPresent),
        );
        assert!(matches!(result, Err(error) if error.to_string() == "未知节点端启动参数"));
    }

    #[test]
    fn legacy_config_key_survives_node_config_write() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agent.toml");
        let legacy_key = "disable_nat";
        fs::write(
            &path,
            format!("server = 'example.com:80'\nsecret = 'fixture-secret'\nuuid = '{UUID}'\n{legacy_key} = true\n"),
        )
        .unwrap();
        let mut config = Config::load_at(&path, [], Err(env::VarError::NotPresent)).unwrap();
        let mut next = config.node_config();
        next.report_interval_secs = 2;
        config.set_node_config(next).unwrap();
        let rewritten: toml::Table = toml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            rewritten.get(legacy_key).and_then(toml::Value::as_bool),
            Some(true)
        );
        assert_eq!(config.report_interval_secs, 2);
        assert_eq!(
            Config::load_at(&path, [], Err(env::VarError::NotPresent))
                .unwrap()
                .report_interval_secs,
            2
        );
    }

    #[cfg(unix)]
    #[test]
    fn missing_uuid_is_saved_once_with_private_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agent.toml");
        fs::write(
            &path,
            "server = 'example.com:80'\nsecret = 'fixture-secret'\n",
        )
        .unwrap();
        let first = Config::load_at(&path, [], Err(env::VarError::NotPresent)).unwrap();
        let second = Config::load_at(&path, [], Err(env::VarError::NotPresent)).unwrap();
        assert_eq!(Uuid::parse_str(first.uuid()).unwrap().get_version_num(), 4);
        assert_eq!(first.uuid(), second.uuid());
        assert_eq!(
            fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}
