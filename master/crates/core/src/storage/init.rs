use super::{migrations, open_writable, Result};
use argon2::{
    password_hash::{
        rand_core::{OsRng, RngCore},
        SaltString,
    },
    Argon2, PasswordHasher,
};
use rusqlite::{params, TransactionBehavior};
use serde_json::json;
use std::{borrow::Cow, fmt::Write as _, path::Path};

pub struct InitOptions<'a> {
    pub panel_port: u16,
    pub agent_address: &'a str,
    pub agent_tls: bool,
    pub site_name: &'a str,
    pub admin_user: &'a str,
    pub password: Option<&'a str>,
}

pub fn valid_agent_address(address: &str) -> bool {
    let Some((host, port)) = address.rsplit_once(':') else {
        return false;
    };
    if !port.bytes().all(|byte| byte.is_ascii_digit())
        || !matches!(port.parse::<u16>(), Ok(1..=u16::MAX))
    {
        return false;
    }
    if let Some(ipv6) = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
    {
        return ipv6.parse::<std::net::Ipv6Addr>().is_ok();
    }
    if host.parse::<std::net::Ipv4Addr>().is_ok() {
        return true;
    }
    let domain = host.strip_suffix('.').unwrap_or(host);
    domain.len() <= 253
        && domain
            .rsplit('.')
            .next()
            .is_some_and(|label| label.bytes().any(|byte| byte.is_ascii_alphabetic()))
        && domain.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

fn random_hex() -> Result<String> {
    let mut bytes = [0; 16];
    OsRng.try_fill_bytes(&mut bytes)?;
    let mut value = String::with_capacity(32);
    for byte in bytes {
        write!(value, "{byte:02x}")?;
    }
    Ok(value)
}

/// 返回仅供本次安装显示的随机口令。
pub fn initialize(
    path: &Path,
    groups: &[migrations::MigrationGroup],
    options: InitOptions<'_>,
) -> Result<Option<String>> {
    if options.panel_port == 0 {
        return Err("端口无效".into());
    }
    if !valid_agent_address(options.agent_address) {
        return Err("节点对接地址无效".into());
    }
    if options.admin_user.is_empty() || options.password == Some("") {
        return Err("管理员用户名和口令不能为空".into());
    }

    let mut connection = open_writable(path)?;
    migrations::apply(&mut connection, groups)?;
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let initialized: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM users WHERE role = 'admin')",
        [],
        |row| row.get(0),
    )?;
    if initialized {
        return Err("已有管理员，无法重复初始化".into());
    }

    let password = match options.password {
        Some(password) => Cow::Borrowed(password),
        None => Cow::Owned(random_hex()?),
    };
    let mut salt = [0; 16];
    OsRng.try_fill_bytes(&mut salt)?;
    let salt = SaltString::encode_b64(&salt)?;
    let hash = Argon2::default().hash_password(password.as_bytes(), &salt)?;
    let secret = random_hex()?;

    let settings = [
        ("site_name", json!(options.site_name)),
        ("hide_footer", json!(false)),
        ("custom_code", json!("")),
        ("dashboard_custom_code", json!("")),
        ("oauth2_callback_host", json!("")),
        ("reserved_hosts", json!([])),
        ("default_packet_size", json!(1200)),
        ("default_probe_mode", json!("small")),
        ("default_probe_interval_secs", json!(30)),
        ("default_agent_update_channel", json!("stable")),
        ("github_mirrors", json!(["https://gh-proxy.org/"])),
        ("dispatch_timeout_secs", json!(60)),
        ("ddns_dns_servers", json!([])),
        ("web_real_ip_header", json!("")),
        ("web_use_direct_ip", json!(true)),
        ("agent_real_ip_header", json!("")),
        ("agent_use_direct_ip", json!(true)),
        (
            "ip_change_notify",
            json!({
                "enabled": false,
                "cover": "exclude",
                "server_ids": [],
                "notification_group_id": null,
                "show_full_ip": false,
            }),
        ),
        ("mcp_enabled", json!(false)),
        ("theme_fallback_enabled", json!(false)),
        ("active_theme_id", json!("default")),
        ("panel_port", json!(options.panel_port)),
        ("agent_address", json!(options.agent_address)),
        ("agent_tls", json!(options.agent_tls)),
    ];
    {
        let mut insert =
            transaction.prepare("INSERT INTO settings (key, value) VALUES (?1, ?2)")?;
        for (key, value) in settings {
            insert.execute(params![key, value.to_string()])?;
        }
    }
    transaction.execute(
        "INSERT INTO users (username, password_hash, role, agent_secret) VALUES (?1, ?2, 'admin', ?3)",
        params![options.admin_user, hash.to_string(), secret],
    )?;
    transaction.commit()?;
    Ok(match password {
        Cow::Borrowed(_) => None,
        Cow::Owned(password) => Some(password),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{open_read_only, MAIN_DB_FILENAME};
    use argon2::{PasswordHash, PasswordVerifier};

    #[test]
    fn address_validation_uses_host_and_port_without_resolving_dns() {
        for address in [
            "example.com:1",
            "example.com.:65535",
            "192.0.2.1:443",
            "[2001:db8::1]:443",
        ] {
            assert!(valid_agent_address(address), "{address}");
        }
        for address in [
            "example.com",
            ":443",
            "https://example.com:443",
            "192.0.2.999:443",
            "2001:db8::1:443",
            "[192.0.2.1]:443",
            "example..com:443",
            "-example.com:443",
            "example.com:0",
            "example.com:65536",
            "example.com:+443",
        ] {
            assert!(!valid_agent_address(address), "{address}");
        }
    }

    fn options() -> InitOptions<'static> {
        InitOptions {
            panel_port: 8080,
            agent_address: "example.com:443",
            agent_tls: true,
            site_name: "示例站点",
            admin_user: "fixture",
            password: Some("example-password"),
        }
    }

    #[test]
    fn init_writes_factory_settings_and_the_first_administrator_atomically() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(MAIN_DB_FILENAME);
        let groups = [migrations::core()];
        let invalid = InitOptions {
            agent_address: "2001:db8::1:443",
            ..options()
        };
        assert!(initialize(&path, &groups, invalid).is_err());
        assert!(!path.exists());
        assert!(initialize(&path, &groups, options()).unwrap().is_none());

        let connection = open_read_only(&path).unwrap();
        let (username, encoded, role, secret, rejected, login): (String, String, String, String, bool, Option<i64>) =
            connection.query_row("SELECT username, password_hash, role, agent_secret, reject_password, last_login_at FROM users", [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?))).unwrap();
        assert_eq!(
            (username.as_str(), role.as_str(), rejected, login),
            ("fixture", "admin", false, None)
        );
        assert_eq!(secret.len(), 32);
        assert!(encoded.starts_with("$argon2id$"));
        Argon2::default()
            .verify_password(b"example-password", &PasswordHash::new(&encoded).unwrap())
            .unwrap();

        let settings: String = connection
            .query_row(
                "SELECT json_group_object(key, json(value)) FROM settings",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&settings).unwrap(),
            json!({
                "site_name": "示例站点", "custom_code": "", "dashboard_custom_code": "",
                "oauth2_callback_host": "", "reserved_hosts": [], "default_packet_size": 1200,
                "default_probe_mode": "small", "default_probe_interval_secs": 30, "default_agent_update_channel": "stable", "github_mirrors": ["https://gh-proxy.org/"], "dispatch_timeout_secs": 60, "ddns_dns_servers": [],
                "web_real_ip_header": "", "web_use_direct_ip": true,
                "agent_real_ip_header": "", "agent_use_direct_ip": true,
                "ip_change_notify": {
                    "enabled": false, "cover": "exclude", "server_ids": [],
                    "notification_group_id": null, "show_full_ip": false
                },
                "mcp_enabled": false, "hide_footer": false, "theme_fallback_enabled": false, "active_theme_id": "default",
                "panel_port": 8080, "agent_address": "example.com:443", "agent_tls": true
            })
        );
        drop(connection);
        assert!(initialize(&path, &groups, options()).is_err());
    }

    #[test]
    fn init_returns_a_generated_password_that_matches_the_stored_hash() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(MAIN_DB_FILENAME);
        let password = initialize(
            &path,
            &[migrations::core()],
            InitOptions {
                password: None,
                ..options()
            },
        )
        .unwrap()
        .unwrap();
        let connection = open_read_only(&path).unwrap();
        let (encoded, secret): (String, String) = connection
            .query_row("SELECT password_hash, agent_secret FROM users", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .unwrap();
        assert!(password.len() >= 6);
        assert_ne!(password, secret);
        Argon2::default()
            .verify_password(password.as_bytes(), &PasswordHash::new(&encoded).unwrap())
            .unwrap();
    }
}
