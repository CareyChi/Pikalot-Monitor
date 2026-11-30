use axum::{
    body::Body,
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    response::{IntoResponse, Response},
};
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "../../../web/dist/"]
struct Web;

const IMMUTABLE: &str = "public, max-age=31536000, immutable";
const INDEX: &str = "index.html";

fn cache_control(path: &str) -> &'static str {
    let hashed = path.starts_with("assets/")
        && path.rsplit_once('.').is_some_and(|(stem, _)| {
            let stem = stem.as_bytes();
            stem.len() > 9
                && stem[stem.len() - 9] == b'-'
                && stem[stem.len() - 8..]
                    .iter()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        });
    if hashed {
        IMMUTABLE
    } else {
        "no-cache"
    }
}

fn parse_quality(value: &str) -> Option<u16> {
    let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
    if fraction.len() > 3 || !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let fraction = fraction
        .bytes()
        .zip([100, 10, 1])
        .map(|(byte, place)| u16::from(byte - b'0') * place)
        .sum();
    match whole {
        "0" => Some(fraction),
        "1" if fraction == 0 => Some(1000),
        _ => None,
    }
}

#[derive(Default)]
struct Encodings {
    br: Option<u16>,
    gzip: Option<u16>,
    identity: Option<u16>,
    wildcard: Option<u16>,
}

impl Encodings {
    fn from_headers(headers: &HeaderMap) -> Self {
        let mut result = Self::default();
        for line in headers
            .get_all(header::ACCEPT_ENCODING)
            .iter()
            .filter_map(|value| value.to_str().ok())
        {
            for entry in line.split(',') {
                let (coding, quality) = match entry.split_once(';') {
                    Some((coding, parameter)) => {
                        let quality = parameter
                            .split_once('=')
                            .filter(|(key, _)| key.trim().eq_ignore_ascii_case("q"))
                            .and_then(|(_, value)| parse_quality(value.trim()))
                            .unwrap_or(0);
                        (coding, quality)
                    }
                    None => (entry, 1000),
                };
                let preference = match coding.trim().to_ascii_lowercase().as_str() {
                    "br" => &mut result.br,
                    "gzip" => &mut result.gzip,
                    "identity" => &mut result.identity,
                    "*" => &mut result.wildcard,
                    _ => continue,
                };
                *preference = Some(preference.map_or(quality, |old| old.max(quality)));
            }
        }
        result
    }

    fn preferred(self) -> [(Option<&'static str>, u16); 3] {
        let wildcard = self.wildcard.unwrap_or(0);
        let identity = self
            .identity
            .unwrap_or(if self.wildcard == Some(0) { 0 } else { 1 });
        let mut options = [
            (Some("br"), self.br.unwrap_or(wildcard)),
            (Some("gzip"), self.gzip.unwrap_or(wildcard)),
            (None, identity),
        ];
        options.sort_by_key(|(_, quality)| std::cmp::Reverse(*quality));
        options
    }
}

pub(super) fn respond(method: &Method, path: &str, headers: &HeaderMap) -> Response {
    if !matches!(*method, Method::GET | Method::HEAD) {
        return (
            StatusCode::METHOD_NOT_ALLOWED,
            [(header::ALLOW, "GET, HEAD")],
        )
            .into_response();
    }
    let key = path.trim_start_matches('/');
    let (key, original) =
        match Web::get(key).filter(|_| !key.ends_with(".br") && !key.ends_with(".gz")) {
            Some(file) => (key, file),
            None if key.starts_with("assets/") || key.ends_with(".br") || key.ends_with(".gz") => {
                return StatusCode::NOT_FOUND.into_response();
            }
            None => (INDEX, Web::get(INDEX).expect("构建产物缺少 index.html")),
        };

    let mut original = Some(original);
    let selected = Encodings::from_headers(headers)
        .preferred()
        .into_iter()
        .find_map(|(encoding, quality)| {
            if quality == 0 {
                return None;
            }
            let file = match encoding {
                Some("br") => Web::get(&format!("{key}.br")),
                Some("gzip") => Web::get(&format!("{key}.gz")),
                None => original.take(),
                _ => unreachable!(),
            };
            file.map(|file| (encoding, file))
        });
    if let Some((encoding, file)) = selected {
        let content_type = mime_guess::from_path(key).first_or_octet_stream();
        let length = file.data.len();
        let body = if *method == Method::HEAD {
            Body::empty()
        } else {
            Body::from(file.data)
        };
        let mut response = (
            [
                (header::CONTENT_TYPE, content_type.essence_str()),
                (header::CACHE_CONTROL, cache_control(key)),
                (header::VARY, "Accept-Encoding"),
            ],
            body,
        )
            .into_response();
        response
            .headers_mut()
            .insert(header::CONTENT_LENGTH, length.into());
        if let Some(encoding) = encoding {
            response
                .headers_mut()
                .insert(header::CONTENT_ENCODING, HeaderValue::from_static(encoding));
        }
        return response;
    }
    (
        StatusCode::NOT_ACCEPTABLE,
        [(header::VARY, "Accept-Encoding")],
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;

    #[tokio::test]
    async fn falls_back_to_index_for_page_routes_but_not_assets() {
        let headers = HeaderMap::new();
        let index = respond(&Method::GET, "/", &headers);
        let fallback = respond(&Method::GET, "/dashboard/nodes/42", &headers);
        assert_eq!(fallback.status(), StatusCode::OK);
        assert_eq!(fallback.headers()[header::CACHE_CONTROL], "no-cache");
        assert_eq!(fallback.headers()[header::CONTENT_TYPE], "text/html");
        assert_eq!(
            to_bytes(fallback.into_body(), 1024 * 1024).await.unwrap(),
            to_bytes(index.into_body(), 1024 * 1024).await.unwrap()
        );
        assert_eq!(
            respond(&Method::GET, "/assets/missing.js", &headers).status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(cache_control("assets/name-DjM7g-_a.js"), IMMUTABLE);
        assert_eq!(cache_control("assets/main.js"), "no-cache");
    }

    #[test]
    fn selects_acceptable_precompressed_variant_and_original_content_type() {
        let mut headers = HeaderMap::new();
        let asset = Web::iter()
            .find(|file| {
                file.starts_with("assets/")
                    && file.ends_with(".js.br")
                    && Web::get(&format!("{}.gz", file.trim_end_matches(".br"))).is_some()
            })
            .unwrap();
        let asset = format!("/{}", asset.trim_end_matches(".br"));
        for (accept, expected) in [
            ("br, gzip", Some("br")),
            ("Br;q=0.2, gzip;q=0.7", Some("gzip")),
            ("*;q=1, br;q=0", Some("gzip")),
            ("br;q=0, gzip;q=0", None),
            ("gzip;q=0.1, identity;q=0.9", None),
        ] {
            headers.insert(header::ACCEPT_ENCODING, HeaderValue::from_static(accept));
            let response = respond(&Method::HEAD, &asset, &headers);
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(response.headers()[header::CACHE_CONTROL], IMMUTABLE);
            assert_eq!(response.headers()[header::VARY], "Accept-Encoding");
            assert_eq!(response.headers()[header::CONTENT_TYPE], "text/javascript");
            assert_eq!(
                response
                    .headers()
                    .get(header::CONTENT_ENCODING)
                    .map(|value| value.to_str().unwrap()),
                expected
            );
        }
        headers.insert(header::ACCEPT_ENCODING, HeaderValue::from_static("*;q=0"));
        assert_eq!(
            respond(&Method::GET, &asset, &headers).status(),
            StatusCode::NOT_ACCEPTABLE
        );
    }
}
