//! Loopback-only request checks. A website the user visits must not be able to drive the API.

use axum::body::Body;
use axum::http::{HeaderValue, Request, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

const LOCAL_HOSTS: &[&str] = &["127.0.0.1", "localhost", "::1", "testserver"];

pub async fn guard(request: Request<Body>, next: Next) -> Response {
    if !request_allowed(
        request.headers().get("origin").and_then(|value| value.to_str().ok()),
        request.headers().get("host").and_then(|value| value.to_str().ok()),
        request.headers().get("sec-fetch-site").and_then(|value| value.to_str().ok()),
    ) {
        return (StatusCode::FORBIDDEN, Json(json!({"detail": "Cross-origin requests are not allowed."}))).into_response();
    }
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    insert(headers, "x-content-type-options", "nosniff");
    insert(headers, "referrer-policy", "no-referrer");
    insert(headers, "x-frame-options", "SAMEORIGIN");
    insert(headers, "permissions-policy", "camera=(), microphone=(), geolocation=()");
    insert(
        headers,
        "content-security-policy",
        "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob: http: https:; font-src 'self' data:; connect-src 'self'; frame-src 'self'; media-src 'self'; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'self'",
    );
    response
}

fn insert(headers: &mut axum::http::HeaderMap, name: &'static str, value: &'static str) {
    if !headers.contains_key(name) {
        if let Ok(value) = HeaderValue::from_str(value) {
            headers.insert(name, value);
        }
    }
}

fn request_allowed(origin: Option<&str>, host: Option<&str>, fetch_site: Option<&str>) -> bool {
    origin_allowed(origin) && host_allowed(host) && fetch_site_allowed(fetch_site)
}

fn origin_allowed(origin: Option<&str>) -> bool {
    let Some(origin) = origin.filter(|value| !value.is_empty()) else { return true };
    let Ok(url) = reqwest_free_parse(origin) else { return false };
    matches!(url.0.as_str(), "http" | "https") && LOCAL_HOSTS[..3].contains(&url.1.as_str())
}

fn host_allowed(host: Option<&str>) -> bool {
    let Some(host) = host.map(str::trim).filter(|value| !value.is_empty()) else { return true };
    let Some(hostname) = extract_host(host) else { return false };
    LOCAL_HOSTS.contains(&hostname.as_str())
}

fn fetch_site_allowed(fetch_site: Option<&str>) -> bool {
    let Some(fetch_site) = fetch_site.map(str::trim).filter(|value| !value.is_empty()) else { return true };
    matches!(fetch_site.to_ascii_lowercase().as_str(), "same-origin" | "same-site" | "none")
}

fn reqwest_free_parse(origin: &str) -> Result<(String, String), ()> {
    let (scheme, rest) = origin.split_once("://").ok_or(())?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let host = extract_host(authority).ok_or(())?;
    if scheme.is_empty() {
        return Err(());
    }
    Ok((scheme.to_ascii_lowercase(), host))
}

fn extract_host(authority: &str) -> Option<String> {
    let authority = authority.trim();
    if authority.is_empty() || authority.contains('\\') {
        return None;
    }
    let host_port = authority.rsplit_once('@').map(|(_, host)| host).unwrap_or(authority);
    if host_port.is_empty() || host_port.chars().any(char::is_whitespace) {
        return None;
    }
    let host = if let Some(rest) = host_port.strip_prefix('[') {
        let (inside, after) = rest.split_once(']')?;
        if !after.is_empty()
            && !after.strip_prefix(':').is_some_and(|port| port.bytes().all(|b| b.is_ascii_digit()))
        {
            return None;
        }
        inside
    } else if host_port.contains(['[', ']']) {
        return None;
    } else {
        match host_port.bytes().filter(|&b| b == b':').count() {
            0 => host_port,
            1 => {
                let (host, port) = host_port.split_once(':')?;
                if !port.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                host
            }
            _ => host_port,
        }
    };
    if host.is_empty() {
        return None;
    }
    Some(host.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::header::{
        CONTENT_SECURITY_POLICY, HOST, ORIGIN, REFERRER_POLICY, X_CONTENT_TYPE_OPTIONS,
        X_FRAME_OPTIONS,
    };
    use axum::routing::get;
    use axum::{middleware, Router};
    use tower::ServiceExt;

    #[test]
    fn origin_allowed_accepts_only_local_http_origins() {
        assert!(origin_allowed(None));
        assert!(origin_allowed(Some("")));
        assert!(origin_allowed(Some("http://localhost:5173")));
        assert!(origin_allowed(Some("https://localhost:8000")));
        assert!(origin_allowed(Some("http://127.0.0.1:8000")));
        assert!(origin_allowed(Some("http://[::1]:8000")));
        assert!(origin_allowed(Some("http://[::1]")));
        assert!(origin_allowed(Some("http://::1")));
        assert!(origin_allowed(Some("HTTP://LOCALHOST:8000")));
        assert!(origin_allowed(Some("http://user@localhost:8000")));
        assert!(origin_allowed(Some("http://user:pass@[::1]:8000/api/health")));

        assert!(!origin_allowed(Some("https://evil.example")));
        assert!(!origin_allowed(Some("http://localhost@evil.example")));
        assert!(!origin_allowed(Some("http://localhost.evil.example:8000")));
        assert!(!origin_allowed(Some("http://[::1]evil.example")));
        assert!(!origin_allowed(Some("http://[::1]:abc")));
        assert!(!origin_allowed(Some("http://testserver:8000")));
        assert!(!origin_allowed(Some("null")));
        assert!(!origin_allowed(Some("file://")));
        assert!(!origin_allowed(Some("ftp://127.0.0.1:8000")));
    }

    #[test]
    fn host_allowed_handles_ipv4_ipv6_case_and_userinfo() {
        assert!(host_allowed(None));
        assert!(host_allowed(Some("")));
        assert!(host_allowed(Some("127.0.0.1:8000")));
        assert!(host_allowed(Some("localhost:5173")));
        assert!(host_allowed(Some("LOCALHOST:8000")));
        assert!(host_allowed(Some("testserver")));
        assert!(host_allowed(Some("TESTSERVER:8000")));
        assert!(host_allowed(Some("[::1]:8000")));
        assert!(host_allowed(Some("[::1]")));
        assert!(host_allowed(Some("::1")));
        assert!(host_allowed(Some("user@localhost:8000")));

        assert!(!host_allowed(Some("rebind.evil.example:8000")));
        assert!(!host_allowed(Some("localhost@evil.example")));
        assert!(!host_allowed(Some("[::1]evil.example")));
        assert!(!host_allowed(Some(":8000")));
    }

    #[test]
    fn fetch_site_allowed_matches_same_origin_policies() {
        assert!(fetch_site_allowed(None));
        assert!(fetch_site_allowed(Some("")));
        assert!(fetch_site_allowed(Some("same-origin")));
        assert!(fetch_site_allowed(Some("SAME-SITE")));
        assert!(fetch_site_allowed(Some("none")));
        assert!(!fetch_site_allowed(Some("cross-site")));
    }

    fn test_app() -> Router {
        Router::new()
            .route("/api/health", get(|| async { "ok" }))
            .route(
                "/api/custom-headers",
                get(|| async {
                    ([(X_FRAME_OPTIONS, "DENY")], "custom")
                }),
            )
            .layer(middleware::from_fn(guard))
    }

    #[tokio::test]
    async fn guard_rejects_cross_origin_and_sets_default_security_headers() {
        let app = test_app();

        let healthy = app
            .clone()
            .oneshot(Request::builder().uri("/api/health").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(healthy.status(), StatusCode::OK);
        assert_eq!(healthy.headers().get(X_CONTENT_TYPE_OPTIONS).unwrap(), "nosniff");
        assert_eq!(healthy.headers().get(REFERRER_POLICY).unwrap(), "no-referrer");
        assert_eq!(healthy.headers().get(X_FRAME_OPTIONS).unwrap(), "SAMEORIGIN");
        assert_eq!(
            healthy.headers().get("permissions-policy").unwrap(),
            "camera=(), microphone=(), geolocation=()"
        );
        assert!(healthy
            .headers()
            .get(CONTENT_SECURITY_POLICY)
            .unwrap()
            .to_str()
            .unwrap()
            .contains("default-src 'self'"));

        let ipv6_ok = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/health")
                    .header(ORIGIN, "http://[::1]:8000")
                    .header(HOST, "[::1]:8000")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ipv6_ok.status(), StatusCode::OK);

        let upper_host_ok = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/health")
                    .header(HOST, "LOCALHOST:8000")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(upper_host_ok.status(), StatusCode::OK);

        let bad_origin = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/health")
                    .header(ORIGIN, "https://evil.example")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_origin.status(), StatusCode::FORBIDDEN);

        let bad_host = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/health")
                    .header(HOST, "rebind.evil.example:8000")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_host.status(), StatusCode::FORBIDDEN);

        let bad_fetch_site = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/health")
                    .header("sec-fetch-site", "cross-site")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_fetch_site.status(), StatusCode::FORBIDDEN);

        let custom = app
            .oneshot(Request::builder().uri("/api/custom-headers").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(custom.status(), StatusCode::OK);
        assert_eq!(custom.headers().get(X_FRAME_OPTIONS).unwrap(), "DENY");
        assert_eq!(custom.headers().get(X_CONTENT_TYPE_OPTIONS).unwrap(), "nosniff");
    }
}
