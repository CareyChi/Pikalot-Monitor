use std::{future::Future, time::Duration};

const TRACE: &str = "https://blog.cloudflare.com/cdn-cgi/trace";
#[allow(dead_code)]
pub(crate) const DEFAULT_MIRROR: &str = "https://gh-proxy.org/";

pub(crate) fn normalize_mirrors(items: Vec<String>) -> Result<Vec<String>, &'static str> {
    let mut mirrors = Vec::new();
    for item in items {
        let item = item.trim();
        let url = if item.contains("://") {
            item.to_owned()
        } else {
            format!("https://{item}")
        };
        let parsed = reqwest::Url::parse(&url).map_err(|_| "镜像地址无效")?;
        if parsed.scheme() != "https"
            || parsed.host_str().is_none()
            || !parsed.username().is_empty()
            || parsed.password().is_some()
            || parsed.query().is_some()
            || parsed.fragment().is_some()
            || !url
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b":/._~-".contains(&b))
        {
            return Err("镜像须为 HTTPS 域名或 URL");
        }
        let prefix = format!("{}/", parsed.as_str().trim_end_matches('/'));
        if !mirrors.contains(&prefix) {
            mirrors.push(prefix);
        }
    }
    Ok(mirrors)
}

fn is_github(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|url| {
        matches!(
            url.host_str(),
            Some("github.com" | "api.github.com" | "raw.githubusercontent.com")
        )
    })
}

fn region(trace: &str) -> Option<&str> {
    let region = trace.lines().find_map(|line| line.strip_prefix("loc="))?;
    (region.len() == 2 && region.bytes().all(|byte| byte.is_ascii_uppercase())).then_some(region)
}

fn ordered_prefixes(country: Option<&str>, mirrors: &[String]) -> Vec<String> {
    if country == Some("CN") && !mirrors.is_empty() {
        mirrors.to_vec()
    } else {
        vec![String::new()]
    }
}

pub(crate) async fn prefixes_for(
    client: &reqwest::Client,
    url: &str,
    mirrors: &[String],
) -> Vec<String> {
    if !is_github(url) || mirrors.is_empty() {
        return vec![String::new()];
    }
    let result = async {
        client
            .get(TRACE)
            .timeout(Duration::from_secs(5))
            .send()
            .await?
            .error_for_status()?
            .text()
            .await
    }
    .await;
    let country = result.as_ref().ok().and_then(|trace| region(trace));
    if country.is_none() {
        tracing::warn!("无法判断公网 IP 地区，直接访问 GitHub");
    }
    ordered_prefixes(country, mirrors)
}

pub(crate) async fn try_prefixes<T, E, F, Fut>(
    prefixes: &[String],
    mut operation: F,
) -> Result<T, E>
where
    F: FnMut(String) -> Fut,
    Fut: Future<Output = Result<T, E>>,
{
    let mut last = None;
    for prefix in prefixes {
        match operation(prefix.clone()).await {
            Ok(value) => return Ok(value),
            Err(error) => last = Some(error),
        }
    }
    Err(last.expect("GitHub 请求路径不能为空"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mainland_only_and_ordered() {
        let mirrors = normalize_mirrors(vec![
            "mirror.example.com".into(),
            DEFAULT_MIRROR.into(),
            "https://mirror.example.com/".into(),
        ])
        .unwrap();
        assert_eq!(mirrors, ["https://mirror.example.com/", DEFAULT_MIRROR]);
        for country in ["JP", "HK", "MO", "TW"] {
            assert_eq!(ordered_prefixes(Some(country), &mirrors), [""]);
        }
        assert_eq!(ordered_prefixes(Some("CN"), &mirrors), mirrors);
        assert_eq!(ordered_prefixes(Some("CN"), &[]), [""]);
        assert_eq!(region("ip=192.0.2.1\r\nloc=CN\r\n"), Some("CN"));
        assert_eq!(region("loc=invalid"), None);
        assert!(normalize_mirrors(vec!["http://example.com".into()]).is_err());
        assert!(normalize_mirrors(vec!["https://example.com/?secret=foo".into()]).is_err());
        assert!(!is_github("https://github.com.example.com/"));
    }

    #[tokio::test]
    async fn falls_back_in_configured_order() {
        let mut attempted = Vec::new();
        let prefixes = vec!["first".into(), "second".into(), "third".into()];
        let result = try_prefixes(&prefixes, |prefix| {
            attempted.push(prefix.clone());
            std::future::ready(if prefix == "second" {
                Ok(42)
            } else {
                Err("unavailable")
            })
        })
        .await;
        assert_eq!(result, Ok(42));
        assert_eq!(attempted, ["first", "second"]);
    }
}
