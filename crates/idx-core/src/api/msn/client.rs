use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::error::IdxError;

use super::raw_types::{
    KeyRatios, MsnQuote, RawChartResponse, RawEarningsResponse, RawEquity, RawFinancialStatement,
    RawInsight, RawNewsFeed, RawScreenerResponse, RawSentiment, ScreenerFilter, ScreenerOrder,
    ScreenerRequest,
};
use super::symbols::resolve_msn_id;
use crate::api::types::{Interval, Period};
use crate::api::{ScreenerScope, ScreenerUniverse};

const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/122.0.0.0 Safari/537.36";
const MSN_ASSETS_BASE_URL: &str = "https://assets.msn.com/service/";
const MSN_API_BASE_URL: &str = "https://api.msn.com/msn/v0/pages/finance/";
const MSN_PUBLIC_FRONTEND_API_KEY: &str = "0QfOX3Vn51YCzitbLaRkTTBadtWpgTN8NZLW0C1SEM";
/// Items requested from a stock's news feed, at least; MSN returns ~40-50.
const NEWS_FETCH_MIN: usize = 50;

pub(super) struct MsnClient {
    agent: ureq::Agent,
}

impl MsnClient {
    pub(super) fn new() -> Self {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(5)))
            .timeout_recv_body(Some(Duration::from_secs(10)))
            .timeout_global(Some(Duration::from_secs(30)))
            .build()
            .into();

        Self { agent }
    }

    #[cfg(not(feature = "testing"))]
    fn mock_error() -> Option<IdxError> {
        None
    }

    #[cfg(not(feature = "testing"))]
    fn mock_body(_endpoint: &str) -> Option<&'static str> {
        None
    }

    #[cfg(feature = "testing")]
    fn mock_error() -> Option<IdxError> {
        if std::env::var("IDX_USE_MOCK_PROVIDER").is_ok() && std::env::var("IDX_MOCK_ERROR").is_ok()
        {
            Some(IdxError::ProviderUnavailable)
        } else {
            None
        }
    }

    #[cfg(feature = "testing")]
    fn mock_body(endpoint: &str) -> Option<&'static str> {
        if std::env::var("IDX_USE_MOCK_PROVIDER").is_err() {
            return None;
        }

        Some(match endpoint {
            "quote" => include_str!("../../../tests/fixtures/msn_quote_bbca.json"),
            "keyratios" => include_str!("../../../tests/fixtures/msn_keyratios_bbca.json"),
            "equities" => include_str!("../../../tests/fixtures/msn_profile_bbca.json"),
            "financialstatements" => {
                include_str!("../../../tests/fixtures/msn_financials_bbca.json")
            }
            "earnings" => include_str!("../../../tests/fixtures/msn_earnings_bbca.json"),
            "sentiment" => include_str!("../../../tests/fixtures/msn_sentiment_bbca.json"),
            "insights" => include_str!("../../../tests/fixtures/msn_insights_bbca.json"),
            "news" => include_str!("../../../tests/fixtures/msn_news_bbca.json"),
            "screener" => include_str!("../../../tests/fixtures/msn_screener_id_topperfs.json"),
            "chart" => include_str!("../../../tests/fixtures/msn_chart_bbca_3m.json"),
            _ => return None,
        })
    }

    fn mock_json<T: DeserializeOwned>(endpoint: &str) -> Result<Option<T>, IdxError> {
        let Some(body) = Self::mock_body(endpoint) else {
            return Ok(None);
        };

        serde_json::from_str(body)
            .map(Some)
            .map_err(|e| IdxError::ParseError(format!("msn {endpoint}: {e}")))
    }

    fn get_json<T: DeserializeOwned>(
        &self,
        url: &str,
        symbol: &str,
        endpoint: &str,
    ) -> Result<T, IdxError> {
        if let Some(err) = Self::mock_error() {
            return Err(err);
        }

        if let Some(mocked) = Self::mock_json(endpoint)? {
            return Ok(mocked);
        }

        let mut wait = Duration::from_millis(500);
        for attempt in 0..3 {
            let response = self
                .agent
                .get(url)
                .header("User-Agent", USER_AGENT)
                .header("Accept", "application/json")
                .header("Accept-Language", "en-US,en;q=0.9,id;q=0.8")
                .header("Origin", "https://www.msn.com")
                .header("Referer", "https://www.msn.com/")
                .call();

            match response {
                Ok(ok) => {
                    return ok
                        .into_body()
                        .read_json::<T>()
                        .map_err(|e| IdxError::ParseError(format!("msn {endpoint}: {e}")));
                }
                Err(ureq::Error::StatusCode(404)) => {
                    return Err(IdxError::SymbolNotFound(symbol.to_string()));
                }
                Err(ureq::Error::StatusCode(429)) => {
                    if attempt < 2 {
                        std::thread::sleep(wait);
                        wait *= 2;
                        continue;
                    }
                    return Err(IdxError::RateLimited);
                }
                Err(ureq::Error::StatusCode(code)) if code >= 500 => {
                    if attempt < 2 {
                        std::thread::sleep(wait);
                        wait *= 2;
                        continue;
                    }
                    return Err(IdxError::Http(format!("msn {endpoint}: status {code}")));
                }
                Err(err) => return Err(IdxError::Http(format!("msn {endpoint}: {err}"))),
            }
        }
        Err(IdxError::RateLimited)
    }

    fn post_json<B: Serialize, T: DeserializeOwned>(
        &self,
        url: &str,
        body: &B,
        symbol: &str,
        endpoint: &str,
    ) -> Result<T, IdxError> {
        if let Some(err) = Self::mock_error() {
            return Err(err);
        }

        if let Some(mocked) = Self::mock_json(endpoint)? {
            return Ok(mocked);
        }

        let mut wait = Duration::from_millis(500);
        for attempt in 0..3 {
            let response = self
                .agent
                .post(url)
                .header("User-Agent", USER_AGENT)
                .header("Accept", "application/json")
                .header("Accept-Language", "en-US,en;q=0.9,id;q=0.8")
                .header("Origin", "https://www.msn.com")
                .header("Referer", "https://www.msn.com/")
                .header("Content-Type", "text/plain;charset=UTF-8")
                .send_json(body);

            match response {
                Ok(ok) => {
                    return ok
                        .into_body()
                        .read_json::<T>()
                        .map_err(|e| IdxError::ParseError(format!("msn {endpoint}: {e}")));
                }
                Err(ureq::Error::StatusCode(404)) => {
                    return Err(IdxError::SymbolNotFound(symbol.to_string()));
                }
                Err(ureq::Error::StatusCode(429)) => {
                    if attempt < 2 {
                        std::thread::sleep(wait);
                        wait *= 2;
                        continue;
                    }
                    return Err(IdxError::RateLimited);
                }
                Err(ureq::Error::StatusCode(code)) if code >= 500 => {
                    if attempt < 2 {
                        std::thread::sleep(wait);
                        wait *= 2;
                        continue;
                    }
                    return Err(IdxError::Http(format!("msn {endpoint}: status {code}")));
                }
                Err(err) => return Err(IdxError::Http(format!("msn {endpoint}: {err}"))),
            }
        }
        Err(IdxError::RateLimited)
    }

    pub(super) fn fetch_quotes(&self, symbol: &str) -> Result<Vec<MsnQuote>, IdxError> {
        let id =
            resolve_msn_id(symbol).ok_or_else(|| IdxError::SymbolNotFound(symbol.to_string()))?;
        let url = format!(
            "{MSN_ASSETS_BASE_URL}Finance/Quotes?apikey={MSN_PUBLIC_FRONTEND_API_KEY}&ids={id}&wrapodata=false"
        );
        self.get_json(&url, symbol, "quote")
    }

    pub(super) fn fetch_key_ratios(&self, symbol: &str) -> Result<Vec<KeyRatios>, IdxError> {
        let id =
            resolve_msn_id(symbol).ok_or_else(|| IdxError::SymbolNotFound(symbol.to_string()))?;
        let url = format!(
            "{MSN_API_BASE_URL}keyratios?apikey={MSN_PUBLIC_FRONTEND_API_KEY}&ids={id}&wrapodata=false"
        );
        self.get_json(&url, symbol, "keyratios")
    }

    pub(super) fn fetch_equities(&self, symbol: &str) -> Result<Vec<RawEquity>, IdxError> {
        let id =
            resolve_msn_id(symbol).ok_or_else(|| IdxError::SymbolNotFound(symbol.to_string()))?;
        let url = format!(
            "{MSN_ASSETS_BASE_URL}Finance/Equities?apikey={MSN_PUBLIC_FRONTEND_API_KEY}&ids={id}&wrapodata=false"
        );
        self.get_json(&url, symbol, "equities")
    }

    pub(super) fn fetch_financial_statements(
        &self,
        symbol: &str,
    ) -> Result<Vec<RawFinancialStatement>, IdxError> {
        let id =
            resolve_msn_id(symbol).ok_or_else(|| IdxError::SymbolNotFound(symbol.to_string()))?;
        let url = format!(
            "{MSN_ASSETS_BASE_URL}Finance/Equities/financialstatements?apikey={MSN_PUBLIC_FRONTEND_API_KEY}&ids={id}&wrapodata=false"
        );
        self.get_json(&url, symbol, "financialstatements")
    }

    pub(super) fn fetch_earnings(&self, symbol: &str) -> Result<RawEarningsResponse, IdxError> {
        let id =
            resolve_msn_id(symbol).ok_or_else(|| IdxError::SymbolNotFound(symbol.to_string()))?;
        let url = format!(
            "{MSN_ASSETS_BASE_URL}Finance/Events/Earnings?apikey={MSN_PUBLIC_FRONTEND_API_KEY}&ids={id}&wrapodata=false"
        );
        self.get_json(&url, symbol, "earnings")
    }

    pub(super) fn fetch_sentiment(&self, symbol: &str) -> Result<Vec<RawSentiment>, IdxError> {
        let id =
            resolve_msn_id(symbol).ok_or_else(|| IdxError::SymbolNotFound(symbol.to_string()))?;
        let url = format!(
            "{MSN_ASSETS_BASE_URL}Finance/SentimentBrowser?apikey={MSN_PUBLIC_FRONTEND_API_KEY}&cm=id-id&it=web&scn=ANON&ids={id}&wrapodata=false&flightId=INeedDau"
        );
        self.get_json(&url, symbol, "sentiment")
    }

    pub(super) fn fetch_insights(&self, symbol: &str) -> Result<Vec<RawInsight>, IdxError> {
        let id =
            resolve_msn_id(symbol).ok_or_else(|| IdxError::SymbolNotFound(symbol.to_string()))?;
        let url = format!(
            "{MSN_API_BASE_URL}insights?apikey={MSN_PUBLIC_FRONTEND_API_KEY}&ids={id}&wrapodata=false"
        );
        self.get_json(&url, symbol, "insights")
    }

    pub(super) fn fetch_news(&self, symbol: &str, limit: usize) -> Result<RawNewsFeed, IdxError> {
        let id =
            resolve_msn_id(symbol).ok_or_else(|| IdxError::SymbolNotFound(symbol.to_string()))?;
        let fetched_before_ranking = limit.max(NEWS_FETCH_MIN);
        let url = format!(
            "{MSN_ASSETS_BASE_URL}MSN/Feed/me?$top={fetched_before_ranking}&apikey={MSN_PUBLIC_FRONTEND_API_KEY}&cm=id-id&contentType=article,video,slideshow&it=web&query=ef_stock_{id}&queryType=entityfeed&responseSchema=cardview&scn=ANON&wrapodata=false"
        );
        self.get_json(&url, symbol, "news")
    }

    fn post_screener(
        &self,
        url: &str,
        request: &ScreenerRequest,
    ) -> Result<RawScreenerResponse, IdxError> {
        #[cfg(feature = "testing")]
        if std::env::var("IDX_USE_MOCK_PROVIDER").is_ok() {
            if let Some(err) = Self::mock_error() {
                return Err(err);
            }
            if let Some(path) = std::env::var_os("IDX_MOCK_MSN_SCREENER_FIXTURE") {
                let body = std::fs::read_to_string(path)
                    .map_err(|e| IdxError::ParseError(format!("msn screener fixture: {e}")))?;
                let mut response: RawScreenerResponse = serde_json::from_str(&body)
                    .map_err(|e| IdxError::ParseError(format!("msn screener fixture: {e}")))?;
                // Model MSN's request-sized batches while preserving its reported
                // total, so complete-list fetching uses the same path as live data.
                if let Some(quotes) = response.quote.as_mut() {
                    quotes.truncate(request.limit);
                }
                return Ok(response);
            }
        }
        self.post_json(url, request, "SCREENER", "screener")
    }

    pub(super) fn fetch_screener(
        &self,
        scope: &ScreenerScope,
    ) -> Result<RawScreenerResponse, IdxError> {
        let url = format!(
            "{MSN_ASSETS_BASE_URL}Finance/Screener?apikey={MSN_PUBLIC_FRONTEND_API_KEY}&wrapodata=false"
        );
        let region = ScreenerFilter {
            key: scope.region.msn_key().to_string(),
            key_group: "st_reg_".to_string(),
            is_range: false,
        };
        let (filter, order) = match scope.universe {
            ScreenerUniverse::List(list) => (
                vec![
                    ScreenerFilter {
                        key: list.to_string(),
                        key_group: "st_list_".to_string(),
                        is_range: false,
                    },
                    region,
                ],
                Some(ScreenerOrder {
                    key: "st_1yr_asc_order".to_string(),
                    dir: "desc".to_string(),
                }),
            ),
            ScreenerUniverse::EveryListedStock => (vec![region], None),
        };
        let mut req = ScreenerRequest {
            filter,
            order,
            return_value_type: if scope.with_dividend_yield {
                vec!["quote".to_string(), "equity".to_string()]
            } else {
                vec!["quote".to_string()]
            },
            screener_type: "stock".to_string(),
            limit: scope.limit.unwrap_or(MSN_SCREENER_FIRST_BATCH),
            page_index: 0,
        };

        if scope.limit.is_some() {
            return self.post_screener(&url, &req);
        }
        let capped = match scope.universe {
            ScreenerUniverse::List(_) => CappedList::Reject,
            ScreenerUniverse::EveryListedStock => CappedList::KeepLargestByMarketCap,
        };
        fetch_complete_screener(
            |limit| {
                req.limit = limit;
                self.post_screener(&url, &req)
            },
            capped,
        )
    }

    pub(super) fn fetch_chart(
        &self,
        symbol: &str,
        period: &Period,
        interval: &Interval,
    ) -> Result<Vec<RawChartResponse>, IdxError> {
        let id =
            resolve_msn_id(symbol).ok_or_else(|| IdxError::SymbolNotFound(symbol.to_string()))?;
        let chart_type = msn_chart_type(period, interval)?;
        let url = format!(
            "{MSN_ASSETS_BASE_URL}Finance/Charts?apikey={MSN_PUBLIC_FRONTEND_API_KEY}&cm=id-id&ids={id}&type={chart_type}&wrapodata=false"
        );
        self.get_json(&url, symbol, "chart")
    }
}

const MSN_SCREENER_FIRST_BATCH: usize = 500;
const MSN_SCREENER_MOST_ROWS_PER_REQUEST: usize = 5000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CappedList {
    Reject,
    KeepLargestByMarketCap,
}

fn fetch_complete_screener(
    mut fetch: impl FnMut(usize) -> Result<RawScreenerResponse, IdxError>,
    capped: CappedList,
) -> Result<RawScreenerResponse, IdxError> {
    let total_count = |response: &RawScreenerResponse| {
        response
            .count
            .and_then(|count| usize::try_from(count).ok())
            .ok_or_else(|| IdxError::ParseError("MSN screener omitted a valid total count".into()))
    };
    let rows = |response: &RawScreenerResponse| response.quote.as_ref().map_or(0, Vec::len);
    let mut response = fetch(MSN_SCREENER_FIRST_BATCH)?;
    let reachable = total_count(&response)?.min(MSN_SCREENER_MOST_ROWS_PER_REQUEST);
    if rows(&response) < reachable {
        response = fetch(reachable)?;
    }
    let count = total_count(&response)?;
    let returned = rows(&response);
    if returned >= count {
        return Ok(response);
    }
    if capped == CappedList::KeepLargestByMarketCap
        && returned >= count.min(MSN_SCREENER_MOST_ROWS_PER_REQUEST)
    {
        crate::runtime::warn(format!(
            "MSN returns at most {MSN_SCREENER_MOST_ROWS_PER_REQUEST} of this region's {count} \
             stocks; the screen ranks the {returned} largest by market cap"
        ));
        return Ok(response);
    }
    Err(IdxError::ParseError(
        "MSN screener returned an incomplete candidate list".into(),
    ))
}

fn msn_chart_type(period: &Period, interval: &Interval) -> Result<&'static str, IdxError> {
    if !matches!(interval, Interval::Day) {
        return Err(IdxError::Unsupported(
            "MSN charts currently support only --interval 1d for IDX history".into(),
        ));
    }

    match period {
        Period::OneMonth => Ok("1M"),
        Period::ThreeMonths => Ok("3M"),
        Period::OneYear => Ok("1Y"),
        _ => Err(IdxError::Unsupported(
            "MSN charts currently support --period 1mo, 3mo, or 1y with --interval 1d".into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::{CappedList, fetch_complete_screener, msn_chart_type};
    use crate::api::msn::raw_types::RawScreenerResponse;
    use crate::api::types::{Interval, Period};
    use crate::error::IdxError;

    fn screener_response(count: Option<usize>, returned: usize) -> RawScreenerResponse {
        serde_json::from_value(serde_json::json!({
            "count": count,
            "quote": (0..returned).map(|index| serde_json::json!({
                "symbol": format!("STOCK{index}"),
                "price": 100
            })).collect::<Vec<_>>()
        }))
        .expect("valid screener response")
    }

    #[test]
    fn full_screener_includes_candidates_beyond_initial_batch() {
        let response = fetch_complete_screener(
            |limit| Ok(screener_response(Some(600), limit.min(600))),
            CappedList::Reject,
        )
        .expect("complete list");
        let symbols: Vec<_> = response
            .quote
            .unwrap()
            .into_iter()
            .map(|quote| quote.symbol.unwrap())
            .collect();
        assert_eq!(
            symbols,
            (0..600)
                .map(|index| format!("STOCK{index}"))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn full_screener_rejects_a_truncated_total_response() {
        for capped in [CappedList::Reject, CappedList::KeepLargestByMarketCap] {
            let err = fetch_complete_screener(|_| Ok(screener_response(Some(600), 500)), capped)
                .expect_err("truncated list must not be ranked as complete");
            assert!(matches!(err, IdxError::ParseError(_)), "{capped:?}");
        }
    }

    #[test]
    fn full_universe_beyond_one_msn_request_keeps_the_largest_rows() {
        let mut requested = Vec::new();
        let msn_caps_rows_per_request = |limit: usize| {
            requested.push(limit);
            Ok(screener_response(Some(6237), limit.min(5000)))
        };
        let response = fetch_complete_screener(
            msn_caps_rows_per_request,
            CappedList::KeepLargestByMarketCap,
        )
        .expect("a market-cap ordered universe is usable when capped");
        assert_eq!(response.quote.unwrap().len(), 5000);
        assert_eq!(
            requested,
            [500, 5000],
            "never ask MSN for more rows than one request returns"
        );

        let err = fetch_complete_screener(
            |limit| Ok(screener_response(Some(6237), limit.min(5000))),
            CappedList::Reject,
        )
        .expect_err("a capped list is not the list");
        assert!(matches!(err, IdxError::ParseError(_)));
    }

    #[test]
    fn full_screener_requires_a_total_count() {
        let err = fetch_complete_screener(|_| Ok(screener_response(None, 500)), CappedList::Reject)
            .expect_err("unknown completeness must not be treated as a full list");
        assert!(matches!(err, IdxError::ParseError(_)));
    }

    #[test]
    fn maps_supported_msn_chart_types() {
        assert_eq!(
            msn_chart_type(&Period::OneMonth, &Interval::Day).unwrap(),
            "1M"
        );
        assert_eq!(
            msn_chart_type(&Period::ThreeMonths, &Interval::Day).unwrap(),
            "3M"
        );
        assert_eq!(
            msn_chart_type(&Period::OneYear, &Interval::Day).unwrap(),
            "1Y"
        );
    }

    #[test]
    fn rejects_unsupported_msn_chart_types() {
        let err = msn_chart_type(&Period::ThreeMonths, &Interval::Week).unwrap_err();
        assert!(matches!(err, IdxError::Unsupported(_)));

        let err = msn_chart_type(&Period::SixMonths, &Interval::Day).unwrap_err();
        assert!(matches!(err, IdxError::Unsupported(_)));
    }
}
