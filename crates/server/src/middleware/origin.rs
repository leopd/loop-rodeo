use std::{net::IpAddr, sync::OnceLock};

use axum::{
    body::Body,
    extract::Request,
    http::{StatusCode, header},
    response::Response,
};
use url::Url;

#[derive(Clone, Debug, Eq, PartialEq)]
struct OriginKey {
    https: bool,
    host: String,
    port: u16,
}

impl OriginKey {
    fn from_origin(origin: &str) -> Option<Self> {
        let url = Url::parse(origin).ok()?;
        let https = match url.scheme() {
            "http" => false,
            "https" => true,
            _ => return None,
        };
        let host = normalize_host(url.host_str()?);
        let port = url.port_or_known_default()?;
        Some(Self { https, host, port })
    }

    fn from_host_header(host: &str, https: bool) -> Option<Self> {
        let authority: axum::http::uri::Authority = host.parse().ok()?;
        let host = normalize_host(authority.host());
        let port = authority.port_u16().unwrap_or_else(|| default_port(https));
        Some(Self { https, host, port })
    }
}

#[allow(clippy::result_large_err)]
pub fn validate_origin<B>(req: &mut Request<B>) -> Result<(), Response> {
    // Checked before, and independently of, Origin: a DNS-rebound page sends
    // an Origin that matches its Host, and sends no Origin at all on GETs.
    if let Some(host) = get_host_header(req)
        && !host_allowed(host, allowed_origins(), machine_hostname())
    {
        tracing::warn!(host, "rejected API request for a Host that is not allowed");
        return Err(forbidden_host(host));
    }

    let Some(origin) = get_origin_header(req) else {
        return Ok(());
    };

    if origin.eq_ignore_ascii_case("null") {
        return Err(forbidden());
    }

    let host = get_host_header(req);

    // quick short-circuit same-origin check
    if host.is_some_and(|host| origin_matches_host(origin, host)) {
        return Ok(());
    }

    let Some(origin_key) = OriginKey::from_origin(origin) else {
        return Err(forbidden());
    };

    if allowed_origins()
        .iter()
        .any(|allowed| allowed == &origin_key)
    {
        return Ok(());
    }

    if let Some(host_key) =
        host.and_then(|host| OriginKey::from_host_header(host, origin_key.https))
        && host_key == origin_key
    {
        return Ok(());
    }

    Err(forbidden())
}

fn get_origin_header<B>(req: &Request<B>) -> Option<&str> {
    get_header(req, header::ORIGIN)
}

fn get_host_header<B>(req: &Request<B>) -> Option<&str> {
    get_header(req, header::HOST)
}

fn get_header<B>(req: &Request<B>, name: header::HeaderName) -> Option<&str> {
    req.headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
}

fn forbidden() -> Response {
    Response::builder()
        .status(StatusCode::FORBIDDEN)
        .body(Body::empty())
        .unwrap_or_else(|_| Response::new(Body::empty()))
}

/// Host-name suffixes whose DNS is run by a tunnel provider, not by whoever
/// owns the name, so they cannot be rebound to 127.0.0.1. Mirrors
/// `server.allowedHosts` in `frontend/vite.config.ts`.
const TUNNEL_HOST_SUFFIXES: &[&str] = &[".ts.net", ".trycloudflare.com"];

/// Whether a request addressed to `host` (the Host header) may reach the API.
///
/// This is the DNS-rebinding defence: a hostile page whose name is rebound to
/// this machine still sends its own name as Host. So only names an attacker
/// cannot point at us are allowed: IP literals, `localhost`, this machine's
/// name, tunnel providers' names, and hosts listed in `VK_ALLOWED_ORIGINS`.
fn host_allowed(host: &str, allowed_origins: &[OriginKey], machine_hostname: Option<&str>) -> bool {
    let Ok(authority) = host.parse::<axum::http::uri::Authority>() else {
        return false;
    };
    let name = normalize_host(authority.host());
    let name = name.trim_end_matches('.');

    if name == "localhost" || name.ends_with(".localhost") || name.parse::<IpAddr>().is_ok() {
        return true;
    }
    if machine_hostname.is_some_and(|m| name == m || name.strip_suffix(".local") == Some(m)) {
        return true;
    }
    if TUNNEL_HOST_SUFFIXES.iter().any(|s| name.ends_with(s)) {
        return true;
    }
    allowed_origins.iter().any(|o| o.host == name)
}

fn machine_hostname() -> Option<&'static str> {
    static HOSTNAME: OnceLock<Option<String>> = OnceLock::new();
    HOSTNAME
        .get_or_init(|| {
            whoami::hostname()
                .ok()
                .map(|h| h.trim_end_matches('.').to_ascii_lowercase())
                .filter(|h| !h.is_empty())
        })
        .as_deref()
}

fn forbidden_host(host: &str) -> Response {
    let message = format!(
        "Vibe Kanban does not accept requests addressed to host '{host}' (DNS-rebinding \
         protection). If you reach Vibe Kanban by this name, add its origin to \
         VK_ALLOWED_ORIGINS, e.g. VK_ALLOWED_ORIGINS=http://{host}\n"
    );
    Response::builder()
        .status(StatusCode::FORBIDDEN)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .body(Body::from(message))
        .unwrap_or_else(|_| forbidden())
}

fn origin_matches_host(origin: &str, host: &str) -> bool {
    origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"))
        .is_some_and(|rest| rest.eq_ignore_ascii_case(host))
}

fn normalize_host(host: &str) -> String {
    let trimmed = host.trim().trim_start_matches('[').trim_end_matches(']');
    let lower = trimmed.to_ascii_lowercase();
    if lower == "localhost" {
        return "localhost".to_string();
    }
    if let Ok(ip) = lower.parse::<IpAddr>() {
        if ip.is_loopback() {
            return "localhost".to_string();
        }
        return ip.to_string();
    }
    lower
}

fn default_port(https: bool) -> u16 {
    if https { 443 } else { 80 }
}

fn allowed_origins() -> &'static Vec<OriginKey> {
    static ALLOWED: OnceLock<Vec<OriginKey>> = OnceLock::new();
    ALLOWED.get_or_init(|| {
        let value = match std::env::var("VK_ALLOWED_ORIGINS") {
            Ok(value) => value,
            Err(_) => return Vec::new(),
        };

        value
            .split(',')
            .filter_map(|origin| OriginKey::from_origin(origin.trim()))
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use axum::http::{Request, header};

    use super::*;

    fn make_request(origin: Option<&str>, host: Option<&str>) -> Request<Body> {
        let mut builder = Request::builder().uri("/test").method("GET");
        if let Some(origin) = origin {
            builder = builder.header(header::ORIGIN, origin);
        }
        if let Some(host) = host {
            builder = builder.header(header::HOST, host);
        }
        builder.body(Body::empty()).unwrap()
    }

    fn is_forbidden(result: Result<(), Response>) -> bool {
        matches!(result, Err(resp) if resp.status() == StatusCode::FORBIDDEN)
    }

    #[test]
    fn no_origin_header_allows_request() {
        let mut req = make_request(None, Some("localhost:3000"));
        assert!(validate_origin(&mut req).is_ok());
    }

    #[test]
    fn null_origin_is_forbidden() {
        for null in ["null", "NULL", "Null"] {
            let mut req = make_request(Some(null), Some("example.com"));
            assert!(is_forbidden(validate_origin(&mut req)));
        }
    }

    #[test]
    fn same_origin_allows_request() {
        // HTTP, HTTPS, with port, case-insensitive
        let cases = [
            ("http://vk.ts.net", "vk.ts.net"),
            ("https://vk.ts.net", "vk.ts.net"),
            ("http://192.168.1.5:8080", "192.168.1.5:8080"),
            ("http://VK.TS.NET", "vk.ts.net"),
        ];
        for (origin, host) in cases {
            let mut req = make_request(Some(origin), Some(host));
            assert!(validate_origin(&mut req).is_ok(), "{origin} vs {host}");
        }
    }

    #[test]
    fn cross_origin_forbidden() {
        let cases = [
            ("http://unknown.com", "vk.ts.net"),       // different host
            ("http://vk.ts.net:8080", "vk.ts.net:80"), // different port
            ("ftp://vk.ts.net", "vk.ts.net"),          // non-http scheme
            ("not-a-valid-url", "vk.ts.net"),          // invalid URL
            ("http://vk.ts.net", ""),                  // missing host (invalid)
        ];
        for (origin, host) in cases {
            let host_opt = if host.is_empty() { None } else { Some(host) };
            let mut req = make_request(Some(origin), host_opt);
            assert!(is_forbidden(validate_origin(&mut req)), "{origin}");
        }
    }

    #[test]
    fn loopback_addresses_normalized_and_equivalent() {
        // All loopback forms normalize to "localhost"
        assert_eq!(
            OriginKey::from_origin("http://localhost:3000")
                .unwrap()
                .host,
            "localhost"
        );
        assert_eq!(
            OriginKey::from_origin("http://127.0.0.1:3000")
                .unwrap()
                .host,
            "localhost"
        );
        assert_eq!(
            OriginKey::from_origin("http://[::1]:3000").unwrap().host,
            "localhost"
        );

        // Cross-loopback requests should be allowed
        let mut req = make_request(Some("http://127.0.0.1:3000"), Some("[::1]:3000"));
        assert!(validate_origin(&mut req).is_ok());
    }

    #[test]
    fn default_ports_handled_correctly() {
        assert_eq!(
            OriginKey::from_origin("http://example.com").unwrap().port,
            80
        );
        assert_eq!(
            OriginKey::from_origin("https://example.com").unwrap().port,
            443
        );

        // Explicit default port matches implicit
        let mut req = make_request(Some("http://vk.ts.net:80"), Some("vk.ts.net"));
        assert!(validate_origin(&mut req).is_ok());
    }

    #[test]
    fn rebound_name_is_forbidden_with_or_without_origin() {
        // A DNS-rebound page: its Origin matches its Host, and GETs carry no Origin.
        for origin in [Some("http://evil.example:3333"), None] {
            let mut req = make_request(origin, Some("evil.example:3333"));
            assert!(is_forbidden(validate_origin(&mut req)), "{origin:?}");
        }
    }

    #[test]
    fn hosts_that_cannot_be_rebound_are_allowed() {
        for host in [
            "localhost:3333",
            "LOCALHOST",
            "localhost.:3333",
            "vk.localhost:3333",
            "127.0.0.1:3333",
            "0.0.0.0:3333",
            "10.66.12.214:3333",
            "[::1]:3333",
            "[fd7a:115c:a1e0::1]:3333",
            "box.tail1f47fe.ts.net",
            "abc-def.trycloudflare.com",
        ] {
            assert!(host_allowed(host, &[], None), "{host}");
        }
    }

    #[test]
    fn other_names_are_forbidden() {
        for host in [
            "evil.example",
            "evil.example.:3333",
            "localhost.evil.example",
            "ts.net.evil.example",
            "127.0.0.1.nip.io",
            "",
            "bad host",
        ] {
            assert!(!host_allowed(host, &[], None), "{host}");
        }
    }

    #[test]
    fn machine_hostname_is_allowed() {
        for host in ["bialyblok:3333", "BIALYBLOK", "bialyblok.local:3333"] {
            assert!(host_allowed(host, &[], Some("bialyblok")), "{host}");
        }
        assert!(!host_allowed(
            "bialyblok.evil.example",
            &[],
            Some("bialyblok")
        ));
        assert!(!host_allowed("bialyblok", &[], None));
    }

    #[test]
    fn hosts_from_allowed_origins_are_allowed_on_any_port() {
        let allowed = [OriginKey::from_origin("https://vk.example.com").unwrap()];
        assert!(host_allowed("vk.example.com", &allowed, None));
        assert!(host_allowed("vk.example.com:3333", &allowed, None));
        assert!(!host_allowed("other.example.com", &allowed, None));
    }

    #[test]
    fn forbidden_host_response_explains_the_fix() {
        let mut req = make_request(None, Some("evil.example:3333"));
        let Err(resp) = validate_origin(&mut req) else {
            panic!("expected 403");
        };
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
        assert_eq!(
            resp.headers()[header::CONTENT_TYPE],
            "text/plain; charset=utf-8"
        );
    }
}
