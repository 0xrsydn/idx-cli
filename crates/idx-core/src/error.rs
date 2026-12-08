use chrono::NaiveDate;
use serde::Serialize;
use thiserror::Error;

#[derive(Debug, Error, Clone)]
pub enum IdxError {
    #[error("symbol not found: {0}")]
    SymbolNotFound(String),
    #[error("provider rate limited")]
    RateLimited,
    #[error("provider unavailable{}", detail_suffix(.0.as_deref()))]
    ProviderUnavailable(Option<String>),
    #[error("unsupported: {0}")]
    Unsupported(String),
    #[error("parse error: {0}")]
    ParseError(String),
    #[error("cache miss: {0}")]
    CacheMiss(String),
    #[error("offline: {0}")]
    Offline(String),
    #[error("config error: {0}")]
    ConfigError(String),
    #[error("io error: {0}")]
    Io(String),
    #[error("http error: {0}")]
    Http(String),
    #[error("auth error: {0}")]
    AuthError(String),
    #[error("database error: {0}")]
    DatabaseError(String),
    #[error("PDF parse error: {0}")]
    PdfParseError(String),
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("no market data: {0}")]
    NoMarketData(String),
    /// Cloudflare answered with a challenge only a browser can solve, on every
    /// client tried. Nothing is wrong with the request, so a later run may pass.
    #[error("cloudflare challenge: {0}")]
    CloudflareChallenge(String),
    /// The upstream refused this client outright (e.g. a CDN's HTTP 403
    /// block page). Retrying does not help; the message says what might.
    #[error("upstream blocked: {0}")]
    UpstreamBlocked(String),
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub enum ErrorCode {
    SymbolNotFound,
    RateLimited,
    ProviderUnavailable,
    Unsupported,
    ParseError,
    CacheMiss,
    Offline,
    ConfigError,
    Io,
    Http,
    AuthError,
    DatabaseError,
    PdfParseError,
    InvalidInput,
    NoMarketData,
    CloudflareChallenge,
    UpstreamBlocked,
}

/// The stable wire form frontends emit, e.g. `SYMBOLNOTFOUND`.
impl std::fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&format!("{self:?}").to_uppercase())
    }
}

impl IdxError {
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::SymbolNotFound(_) => ErrorCode::SymbolNotFound,
            Self::RateLimited => ErrorCode::RateLimited,
            Self::ProviderUnavailable(_) => ErrorCode::ProviderUnavailable,
            Self::Unsupported(_) => ErrorCode::Unsupported,
            Self::ParseError(_) => ErrorCode::ParseError,
            Self::CacheMiss(_) => ErrorCode::CacheMiss,
            Self::Offline(_) => ErrorCode::Offline,
            Self::ConfigError(_) => ErrorCode::ConfigError,
            Self::Io(_) => ErrorCode::Io,
            Self::Http(_) => ErrorCode::Http,
            Self::AuthError(_) => ErrorCode::AuthError,
            Self::DatabaseError(_) => ErrorCode::DatabaseError,
            Self::PdfParseError(_) => ErrorCode::PdfParseError,
            Self::InvalidInput(_) => ErrorCode::InvalidInput,
            Self::NoMarketData(_) => ErrorCode::NoMarketData,
            Self::CloudflareChallenge(_) => ErrorCode::CloudflareChallenge,
            Self::UpstreamBlocked(_) => ErrorCode::UpstreamBlocked,
        }
    }

    /// Exit status by error class, so scripts can branch without parsing
    /// stderr. Clap usage errors also exit 2.
    pub fn exit_code(&self) -> i32 {
        match self.code() {
            ErrorCode::InvalidInput | ErrorCode::ConfigError => 2,
            ErrorCode::SymbolNotFound | ErrorCode::NoMarketData | ErrorCode::CacheMiss => 3,
            ErrorCode::Http
            | ErrorCode::RateLimited
            | ErrorCode::ProviderUnavailable
            | ErrorCode::Offline
            | ErrorCode::AuthError
            | ErrorCode::UpstreamBlocked => 4,
            ErrorCode::Unsupported => 5,
            ErrorCode::CloudflareChallenge => 6,
            ErrorCode::Io
            | ErrorCode::ParseError
            | ErrorCode::DatabaseError
            | ErrorCode::PdfParseError => 1,
        }
    }

    pub fn check_date_order(from: NaiveDate, to: NaiveDate) -> Result<(), Self> {
        if from > to {
            return Err(Self::InvalidInput(format!(
                "from date {from} is after to date {to}"
            )));
        }
        Ok(())
    }

    pub fn is_upstream_wide(&self) -> bool {
        matches!(
            self,
            Self::ProviderUnavailable(_)
                | Self::RateLimited
                | Self::UpstreamBlocked(_)
                | Self::CloudflareChallenge(_)
        )
    }
}

fn detail_suffix(detail: Option<&str>) -> String {
    detail
        .map(|detail| format!(": {detail}"))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::{ErrorCode, IdxError};

    #[test]
    fn display_and_code_work() {
        let err = IdxError::SymbolNotFound("BBCA".to_string());
        assert_eq!(err.to_string(), "symbol not found: BBCA");
        assert_eq!(err.code(), ErrorCode::SymbolNotFound);

        let parse = IdxError::ParseError("bad json".to_string());
        assert_eq!(parse.code(), ErrorCode::ParseError);

        let unsupported = IdxError::Unsupported("history unavailable".to_string());
        assert_eq!(unsupported.code(), ErrorCode::Unsupported);
    }

    #[test]
    fn upstream_blocked_has_its_own_wire_code_and_network_exit() {
        let blocked = IdxError::UpstreamBlocked("stockbit.com: HTTP 403".to_string());
        assert_eq!(blocked.code().to_string(), "UPSTREAMBLOCKED");
        assert_eq!(blocked.exit_code(), 4);
    }

    #[test]
    fn provider_unavailable_reads_the_same_with_or_without_a_detail() {
        assert_eq!(
            IdxError::ProviderUnavailable(None).to_string(),
            "provider unavailable"
        );
        let detailed = IdxError::ProviderUnavailable(Some("IPOT: HTTP 502".to_string()));
        assert_eq!(detailed.to_string(), "provider unavailable: IPOT: HTTP 502");
        assert_eq!(detailed.code().to_string(), "PROVIDERUNAVAILABLE");
        assert_eq!(detailed.exit_code(), 4);
    }

    #[test]
    fn only_failures_of_the_whole_source_are_upstream_wide() {
        for wide in [
            IdxError::ProviderUnavailable(None),
            IdxError::RateLimited,
            IdxError::UpstreamBlocked(String::new()),
            IdxError::CloudflareChallenge(String::new()),
        ] {
            assert!(wide.is_upstream_wide(), "{wide:?}");
        }
        for one_request in [
            IdxError::SymbolNotFound("BBCA".to_string()),
            IdxError::Http(String::new()),
            IdxError::ParseError(String::new()),
            IdxError::NoMarketData(String::new()),
            IdxError::InvalidInput(String::new()),
        ] {
            assert!(!one_request.is_upstream_wide(), "{one_request:?}");
        }
    }

    #[test]
    fn every_inverted_date_range_reads_the_same() {
        use crate::corporate::types::CalendarRange;
        use crate::movements::types::MovementQuery;
        let day = |d| chrono::NaiveDate::from_ymd_opt(2026, 10, d).unwrap();
        let inverted = [
            IdxError::check_date_order(day(16), day(12)).unwrap_err(),
            CalendarRange::from_args(Some("2026-10-16"), Some("2026-10-12"), day(18)).unwrap_err(),
            MovementQuery::from_args(None, Some("2026-10-16"), Some("2026-10-12"), None, 1)
                .unwrap_err(),
        ];
        for err in inverted {
            assert_eq!(err.code(), ErrorCode::InvalidInput);
            assert_eq!(
                err.to_string(),
                "invalid input: from date 2026-10-16 is after to date 2026-10-12"
            );
        }
        assert!(IdxError::check_date_order(day(12), day(12)).is_ok());
    }

    const EVERY_CODE: [ErrorCode; 17] = [
        ErrorCode::SymbolNotFound,
        ErrorCode::RateLimited,
        ErrorCode::ProviderUnavailable,
        ErrorCode::Unsupported,
        ErrorCode::ParseError,
        ErrorCode::CacheMiss,
        ErrorCode::Offline,
        ErrorCode::ConfigError,
        ErrorCode::Io,
        ErrorCode::Http,
        ErrorCode::AuthError,
        ErrorCode::DatabaseError,
        ErrorCode::PdfParseError,
        ErrorCode::InvalidInput,
        ErrorCode::NoMarketData,
        ErrorCode::CloudflareChallenge,
        ErrorCode::UpstreamBlocked,
    ];

    fn pinned_contract(code: ErrorCode) -> (IdxError, &'static str, i32) {
        let detail = String::new();
        match code {
            ErrorCode::SymbolNotFound => (IdxError::SymbolNotFound(detail), "SYMBOLNOTFOUND", 3),
            ErrorCode::RateLimited => (IdxError::RateLimited, "RATELIMITED", 4),
            ErrorCode::ProviderUnavailable => (
                IdxError::ProviderUnavailable(None),
                "PROVIDERUNAVAILABLE",
                4,
            ),
            ErrorCode::Unsupported => (IdxError::Unsupported(detail), "UNSUPPORTED", 5),
            ErrorCode::ParseError => (IdxError::ParseError(detail), "PARSEERROR", 1),
            ErrorCode::CacheMiss => (IdxError::CacheMiss(detail), "CACHEMISS", 3),
            ErrorCode::Offline => (IdxError::Offline(detail), "OFFLINE", 4),
            ErrorCode::ConfigError => (IdxError::ConfigError(detail), "CONFIGERROR", 2),
            ErrorCode::Io => (IdxError::Io(detail), "IO", 1),
            ErrorCode::Http => (IdxError::Http(detail), "HTTP", 4),
            ErrorCode::AuthError => (IdxError::AuthError(detail), "AUTHERROR", 4),
            ErrorCode::DatabaseError => (IdxError::DatabaseError(detail), "DATABASEERROR", 1),
            ErrorCode::PdfParseError => (IdxError::PdfParseError(detail), "PDFPARSEERROR", 1),
            ErrorCode::InvalidInput => (IdxError::InvalidInput(detail), "INVALIDINPUT", 2),
            ErrorCode::NoMarketData => (IdxError::NoMarketData(detail), "NOMARKETDATA", 3),
            ErrorCode::CloudflareChallenge => (
                IdxError::CloudflareChallenge(detail),
                "CLOUDFLARECHALLENGE",
                6,
            ),
            ErrorCode::UpstreamBlocked => (IdxError::UpstreamBlocked(detail), "UPSTREAMBLOCKED", 4),
        }
    }

    #[test]
    fn every_error_code_keeps_its_wire_name_and_exit_status() {
        for code in EVERY_CODE {
            let (error, wire, exit) = pinned_contract(code);
            assert_eq!(
                error.code(),
                code,
                "{wire} is built from the wrong IdxError"
            );
            assert_eq!(
                code.to_string(),
                wire,
                "the wire code is a public contract for scripts and agents"
            );
            assert_eq!(
                error.exit_code(),
                exit,
                "{wire} exit status changed; scripts branch on it, so make it a deliberate, \
                 announced change"
            );
        }
        let mut wires: Vec<String> = EVERY_CODE.iter().map(ToString::to_string).collect();
        wires.sort();
        wires.dedup();
        assert_eq!(
            wires.len(),
            EVERY_CODE.len(),
            "EVERY_CODE lists a code twice"
        );
    }
}
