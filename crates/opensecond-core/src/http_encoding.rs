//! Pure HTTP `Accept-Encoding` content-encoding negotiation (RFC 9110).

/// Response content encodings supported by the server's pre-compressed cache.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContentEncoding {
    /// Uncompressed body.
    Identity,
    /// `gzip` content coding.
    Gzip,
    /// `zstd` content coding.
    Zstd,
}

impl ContentEncoding {
    /// The HTTP `Content-Encoding` header value, or `None` for identity encoding.
    #[must_use]
    pub const fn header_value(self) -> Option<&'static str> {
        match self {
            Self::Identity => None,
            Self::Gzip => Some("gzip"),
            Self::Zstd => Some("zstd"),
        }
    }
}

/// Negotiates the preferred [`ContentEncoding`] from an HTTP `Accept-Encoding` header value.
///
/// Honors quality factors (`;q=0..=1`), treats `q=0` as explicitly rejected, applies wildcard `*`
/// fallback to codings not named explicitly, and prefers `zstd` over `gzip` when qualities tie.
#[must_use]
pub fn negotiate_encoding(accept_encoding: Option<&str>) -> ContentEncoding {
    let Some(raw) = accept_encoding else {
        return ContentEncoding::Identity;
    };
    let mut zstd_q: Option<f32> = None;
    let mut gzip_q: Option<f32> = None;
    let mut star_q: Option<f32> = None;

    for part in raw.split(',') {
        let mut segments = part.split(';');
        let Some(token) = segments
            .next()
            .map(|t| t.trim().to_ascii_lowercase())
            .filter(|t| !t.is_empty())
        else {
            continue;
        };
        let mut q = 1.0_f32;
        let mut valid = true;
        for param in segments {
            let trimmed = param.trim();
            if let Some(val) = trimmed
                .strip_prefix("q=")
                .or_else(|| trimmed.strip_prefix("Q="))
            {
                if let Ok(parsed) = val.trim().parse::<f32>()
                    && parsed.is_finite()
                    && (0.0..=1.0).contains(&parsed)
                {
                    q = parsed;
                } else {
                    valid = false;
                }
                break;
            }
        }
        if !valid {
            continue;
        }
        match token.as_str() {
            "zstd" => zstd_q = Some(zstd_q.map_or(q, |prev| prev.max(q))),
            "gzip" | "x-gzip" => gzip_q = Some(gzip_q.map_or(q, |prev| prev.max(q))),
            "*" => star_q = Some(star_q.map_or(q, |prev| prev.max(q))),
            _ => {}
        }
    }

    let zstd = zstd_q.or(star_q).unwrap_or(0.0);
    let gzip = gzip_q.or(star_q).unwrap_or(0.0);
    if zstd > 0.0 && zstd >= gzip {
        ContentEncoding::Zstd
    } else if gzip > 0.0 {
        ContentEncoding::Gzip
    } else {
        ContentEncoding::Identity
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_zstd_on_tie_and_respects_quality_and_rejection() {
        assert_eq!(negotiate_encoding(None), ContentEncoding::Identity);
        assert_eq!(negotiate_encoding(Some("")), ContentEncoding::Identity);
        assert_eq!(
            negotiate_encoding(Some("gzip, deflate, zstd")),
            ContentEncoding::Zstd
        );
        assert_eq!(
            negotiate_encoding(Some("zstd, gzip")),
            ContentEncoding::Zstd
        );
        assert_eq!(
            negotiate_encoding(Some("gzip, deflate")),
            ContentEncoding::Gzip
        );
        assert_eq!(
            negotiate_encoding(Some("zstd;q=0, gzip")),
            ContentEncoding::Gzip
        );
        assert_eq!(
            negotiate_encoding(Some("gzip;q=0.5, zstd;q=0.9")),
            ContentEncoding::Zstd
        );
        assert_eq!(
            negotiate_encoding(Some("gzip;q=1.0, zstd;q=0.5")),
            ContentEncoding::Gzip
        );
        assert_eq!(negotiate_encoding(Some("*")), ContentEncoding::Zstd);
        assert_eq!(negotiate_encoding(Some("*;q=0")), ContentEncoding::Identity);
        assert_eq!(
            negotiate_encoding(Some("zstd;q=0, *")),
            ContentEncoding::Gzip
        );
        assert_eq!(
            negotiate_encoding(Some("zstd;q=0, gzip;q=0, *")),
            ContentEncoding::Identity
        );
        assert_eq!(
            negotiate_encoding(Some("zstd;q=bad, gzip")),
            ContentEncoding::Gzip
        );
        assert_eq!(ContentEncoding::Identity.header_value(), None);
        assert_eq!(ContentEncoding::Gzip.header_value(), Some("gzip"));
        assert_eq!(ContentEncoding::Zstd.header_value(), Some("zstd"));
    }
}
