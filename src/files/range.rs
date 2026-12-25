//! HTTP range requests (RFC 9110, section 14): which part of a file a
//! browser asks for. Safari plays a video only from a server that answers
//! them, and every browser needs them to skip ahead.

use axum::http::{HeaderMap, header};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wanted {
    /// The whole file: no range, or one that has to be ignored.
    Whole,
    /// Bytes `start` to `end`, both included.
    Part { start: u64, end: u64 },
    /// A range that starts after the end of the file.
    Impossible,
}

/// What `headers` ask for of a file of `size` bytes, whose current entity
/// tag is `etag`.
pub fn wanted(headers: &HeaderMap, etag: &str, size: u64) -> Wanted {
    let Some(range) = headers
        .get(header::RANGE)
        .and_then(|value| value.to_str().ok())
    else {
        return Wanted::Whole;
    };
    // The rest of a file the browser has part of, only if it is still that
    // file. No dates are sent, so one can't match.
    let changed = headers
        .get(header::IF_RANGE)
        .is_some_and(|validator| validator.as_bytes() != etag.as_bytes());
    if changed {
        return Wanted::Whole;
    }
    parse(range, size)
}

/// Reads one `bytes=` range. Several at once, other units and nonsense get
/// the whole file, which the standard allows.
fn parse(range: &str, size: u64) -> Wanted {
    let Some((unit, range)) = range.split_once('=') else {
        return Wanted::Whole;
    };
    if !unit.trim().eq_ignore_ascii_case("bytes") {
        return Wanted::Whole;
    }
    let Some((first, last)) = range.trim().split_once('-') else {
        return Wanted::Whole;
    };
    let final_byte = size.checked_sub(1);
    let (start, end) = match (number(first), number(last)) {
        (Some(start), Some(end)) if end < start => return Wanted::Whole,
        (Some(start), end) if end.is_some() || last.is_empty() => (start, end.unwrap_or(u64::MAX)),
        // The last so many bytes.
        (None, Some(length)) if first.is_empty() => {
            if length == 0 {
                return Wanted::Impossible;
            }
            (size.saturating_sub(length), u64::MAX)
        }
        _ => return Wanted::Whole,
    };
    match final_byte {
        Some(final_byte) if start <= final_byte => Wanted::Part {
            start,
            end: end.min(final_byte),
        },
        _ => Wanted::Impossible,
    }
}

/// A plain decimal number; one too large to hold counts as the largest.
fn number(text: &str) -> Option<u64> {
    (!text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| text.parse().unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    const fn part(start: u64, end: u64) -> Wanted {
        Wanted::Part { start, end }
    }

    #[test]
    fn reads_single_ranges() {
        assert_eq!(parse("bytes=0-1", 100), part(0, 1));
        assert_eq!(parse("bytes=0-", 100), part(0, 99));
        assert_eq!(parse("bytes=40-49", 100), part(40, 49));
        assert_eq!(parse("Bytes=99-99", 100), part(99, 99));
        // Ends past the file stop at its end.
        assert_eq!(parse("bytes=90-500", 100), part(90, 99));
        assert_eq!(parse("bytes=5-99999999999999999999999", 100), part(5, 99));
        assert_eq!(parse("bytes=-10", 100), part(90, 99));
        assert_eq!(parse("bytes=-500", 100), part(0, 99));
    }

    #[test]
    fn refuses_ranges_after_the_end() {
        for range in [
            "bytes=100-",
            "bytes=100-200",
            "bytes=-0",
            "bytes=99999999999999999999999-",
        ] {
            assert_eq!(parse(range, 100), Wanted::Impossible, "{range}");
        }
        assert_eq!(parse("bytes=0-", 0), Wanted::Impossible);
        assert_eq!(parse("bytes=-5", 0), Wanted::Impossible);
    }

    #[test]
    fn ignores_what_it_cannot_read() {
        for range in [
            "bytes=9-1",
            "bytes=0-1,5-9",
            "bytes=-",
            "bytes=",
            "bytes",
            "bytes=a-b",
            "bytes=1-b",
            "bytes=+1-5",
            "bytes=--5",
            "items=0-1",
            "",
        ] {
            assert_eq!(parse(range, 100), Wanted::Whole, "{range}");
        }
    }

    #[test]
    fn continues_only_the_same_file() {
        let mut headers = HeaderMap::new();
        assert_eq!(wanted(&headers, "\"abc\"", 100), Wanted::Whole);
        headers.insert(header::RANGE, HeaderValue::from_static("bytes=5-9"));
        assert_eq!(wanted(&headers, "\"abc\"", 100), part(5, 9));
        headers.insert(header::IF_RANGE, HeaderValue::from_static("\"abc\""));
        assert_eq!(wanted(&headers, "\"abc\"", 100), part(5, 9));
        for other in ["\"abd\"", "W/\"abc\"", "Wed, 21 Oct 2026 07:28:00 GMT"] {
            headers.insert(header::IF_RANGE, HeaderValue::from_static(other));
            assert_eq!(wanted(&headers, "\"abc\"", 100), Wanted::Whole, "{other}");
        }
    }
}
