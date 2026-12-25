//! Compresses pages, scripts and styles for browsers that take gzip.
//!
//! A channel page is mostly repeated markup and shrinks to a fifteenth,
//! which is what someone on a slow connection waits for. Files people
//! uploaded are left alone: they stream from disk, and most are compressed
//! already.

use std::io::Write as _;

use axum::{
    body::{Body, HttpBody as _},
    extract::Request,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::Next,
    response::Response,
};
use flate2::{Compression, write::GzEncoder};

/// Below this, the headers and the work cost more than they save.
const SMALLEST: u64 = 1024;
/// Above this, a response isn't a page.
const LARGEST: u64 = 8 * 1024 * 1024;
/// Above this, compressing takes long enough to leave the async threads.
const QUICK: usize = 32 * 1024;

pub async fn gzip(request: Request, next: Next) -> Response {
    let accepted = accepts_gzip(request.headers());
    let response = next.run(request).await;
    if !is_text(response.headers())
        || response.headers().contains_key(header::CONTENT_ENCODING)
        || response.headers().contains_key(header::ACCEPT_RANGES)
        || response.status() == StatusCode::PARTIAL_CONTENT
        || !response
            .body()
            .size_hint()
            .exact()
            .is_some_and(|size| (SMALLEST..=LARGEST).contains(&size))
    {
        return response;
    }
    let (mut parts, body) = response.into_parts();
    // A cache in between must not hand the compressed one to a client that
    // can't read it.
    parts
        .headers
        .append(header::VARY, HeaderValue::from_static("accept-encoding"));
    if !accepted {
        return Response::from_parts(parts, body);
    }
    let limit = usize::try_from(LARGEST).unwrap_or(usize::MAX);
    let Ok(plain) = axum::body::to_bytes(body, limit).await else {
        // The body was in memory, so reading it doesn't fail.
        parts.status = StatusCode::INTERNAL_SERVER_ERROR;
        return Response::from_parts(parts, Body::empty());
    };
    let packed = if plain.len() > QUICK {
        let copy = plain.clone();
        tokio::task::spawn_blocking(move || pack(&copy))
            .await
            .ok()
            .flatten()
    } else {
        pack(&plain)
    };
    let Some(packed) = packed else {
        return Response::from_parts(parts, Body::from(plain));
    };
    parts
        .headers
        .insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    parts.headers.remove(header::CONTENT_LENGTH);
    Response::from_parts(parts, Body::from(packed))
}

fn pack(plain: &[u8]) -> Option<Vec<u8>> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(plain).ok()?;
    encoder.finish().ok()
}

/// Whether the client takes gzip: named, or covered by `*`, and not with a
/// quality of zero.
fn accepts_gzip(headers: &HeaderMap) -> bool {
    headers
        .get_all(header::ACCEPT_ENCODING)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|coding| {
            let mut parts = coding.split(';').map(str::trim);
            let named = parts
                .next()
                .is_some_and(|name| name.eq_ignore_ascii_case("gzip") || name == "*");
            let refused = parts.any(|part| {
                part.strip_prefix("q=")
                    .and_then(|quality| quality.parse::<f32>().ok())
                    .is_some_and(|quality| quality <= 0.0)
            });
            named && !refused
        })
}

fn is_text(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|kind| {
            matches!(
                kind.trim(),
                "text/html"
                    | "text/css"
                    | "text/javascript"
                    | "application/json"
                    | "application/manifest+json"
                    | "image/svg+xml"
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn accepts(value: &'static str) -> bool {
        let mut headers = HeaderMap::new();
        headers.insert(header::ACCEPT_ENCODING, HeaderValue::from_static(value));
        accepts_gzip(&headers)
    }

    #[test]
    fn only_clients_that_take_gzip_get_it() {
        assert!(accepts("gzip, deflate, br"));
        assert!(accepts("br;q=1.0, GZIP;q=0.5"));
        assert!(accepts("*"));
        assert!(!accepts("br"));
        assert!(!accepts("gzip;q=0"));
        assert!(!accepts_gzip(&HeaderMap::new()));
    }
}
