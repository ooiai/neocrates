use axum::extract::Request;

use super::trace::extract_request_ip;

/// Get the client IP, request URI, and HTTP method
pub fn get_request_host(request: &Request) -> (String, String, String) {
    let request_ip = extract_request_ip(request.headers()).unwrap_or_else(|| "unknown".to_string());
    let uri = request.uri().path();
    let method = request.method().to_string();
    (request_ip, uri.to_string(), method)
}

#[cfg(test)]
mod tests {
    use axum::{
        body::Body,
        http::{HeaderValue, Request},
    };

    use super::get_request_host;

    #[test]
    fn request_host_uses_unknown_when_proxy_headers_are_missing() {
        let request = Request::builder()
            .method("POST")
            .uri("/protected")
            .body(Body::empty())
            .expect("request");

        assert_eq!(
            get_request_host(&request),
            (
                "unknown".to_string(),
                "/protected".to_string(),
                "POST".to_string(),
            )
        );
    }

    #[test]
    fn request_host_ignores_an_invalid_real_ip_and_uses_forwarded_ip() {
        let mut request = Request::builder()
            .uri("/protected")
            .body(Body::empty())
            .expect("request");
        request.headers_mut().insert(
            "x-real-ip",
            HeaderValue::from_bytes(&[0xff]).expect("opaque header value"),
        );
        request.headers_mut().insert(
            "x-forwarded-for",
            HeaderValue::from_static("10.0.0.8, 10.0.0.9"),
        );

        assert_eq!(get_request_host(&request).0, "10.0.0.8");
    }
}
