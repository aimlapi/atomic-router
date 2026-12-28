//! User usage analytics (D251): hourly rollup maintenance in the request insert
//! transaction, UTC time helpers, rollup pruning and a structured query builder over
//! whitelisted dimensions/metrics/filters (no raw SQL from callers), with opt-in
//! percentiles computed from the raw `requests` table.

use std::collections::BTreeMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use atomic_router_shared::surface::RequestStatus;
use rusqlite::functions::{Aggregate, Context, FunctionFlags};
use rusqlite::types::Value;
use rusqlite::{Connection, params};

use crate::rows::{AttemptRow, RequestRow};
use crate::{Db, Result, StoreError};

/// Query deadline for analytics reads (`timeout` after this many ms, D251).
pub const ANALYTICS_QUERY_TIMEOUT_MS: u64 = 3_000;
/// Default row limit for `admin_analytics_query`.
pub const ANALYTICS_DEFAULT_LIMIT: i64 = 100;
/// Maximum row limit for `admin_analytics_query` (`limit` argument).
pub const ANALYTICS_MAX_LIMIT: i64 = 500;

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

/// Nano-USD integer representation of a USD cost (`ROUND(cost_usd * 1e9)`).
pub fn cost_nanos(cost_usd: f64) -> i64 {
    if !cost_usd.is_finite() {
        return 0;
    }
    (cost_usd * 1_000_000_000.0)
        .round()
        .clamp(i64::MIN as f64, i64::MAX as f64) as i64
}

// ---------------------------------------------------------------------------
// UTC calendar helpers (no date dependency; RFC 3339 and unix ms only)
// ---------------------------------------------------------------------------

const DAY_MS: i64 = 86_400_000;

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let mp = if m > 2 { m - 3 } else { m + 9 } as u64;
    let doy = (153 * mp + 2) / 5 + d as u64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

fn is_leap(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// Breaks unix milliseconds into `(year, month, day, hour, minute, second, millis)` UTC.
pub fn civil_utc(ms: i64) -> (i64, u32, u32, u32, u32, u32, u32) {
    let days = ms.div_euclid(DAY_MS);
    let day_ms = ms.rem_euclid(DAY_MS);
    let (year, month, day) = civil_from_days(days);
    let hour = (day_ms / 3_600_000) as u32;
    let minute = ((day_ms % 3_600_000) / 60_000) as u32;
    let second = ((day_ms % 60_000) / 1_000) as u32;
    let millis = (day_ms % 1_000) as u32;
    (year, month, day, hour, minute, second, millis)
}

fn civil_to_ms(
    year: i64,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
    millis: u32,
) -> Option<i64> {
    if !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) {
        return None;
    }
    if hour > 23 || minute > 59 || second > 59 || millis > 999 {
        return None;
    }
    let days = days_from_civil(year, month, day);
    Some(
        days.checked_mul(DAY_MS)?
            + i64::from(hour) * 3_600_000
            + i64::from(minute) * 60_000
            + i64::from(second) * 1_000
            + i64::from(millis),
    )
}

/// Formats unix milliseconds as RFC 3339 UTC with millisecond precision.
pub fn format_iso_ms(ms: i64) -> String {
    let (year, month, day, hour, minute, second, millis) = civil_utc(ms);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

/// The rollup hour key (`YYYY-MM-DDTHH:00Z`) containing unix milliseconds `ms`.
pub fn hour_key(ms: i64) -> String {
    let (year, month, day, hour, _, _, _) = civil_utc(ms);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:00Z")
}

fn parse_rfc3339_ms(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    if bytes.len() < 20 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    if bytes[10] != b'T' && bytes[10] != b't' {
        return None;
    }
    let year: i64 = text.get(0..4)?.parse().ok()?;
    let month: u32 = text.get(5..7)?.parse().ok()?;
    let day: u32 = text.get(8..10)?.parse().ok()?;
    let rest = &text[11..];
    // Split the timezone suffix.
    let (time_part, offset_ms): (&str, i64) = if let Some(stripped) = rest.strip_suffix(['Z', 'z'])
    {
        (stripped, 0)
    } else {
        let index = rest.rfind(['+', '-'])?;
        let (time, zone) = rest.split_at(index);
        let sign = if zone.starts_with('-') { -1 } else { 1 };
        let zone = &zone[1..];
        let (h, m) = match zone.len() {
            5 if zone.as_bytes()[2] == b':' => (
                zone[0..2].parse::<i64>().ok()?,
                zone[3..5].parse::<i64>().ok()?,
            ),
            4 => (
                zone[0..2].parse::<i64>().ok()?,
                zone[2..4].parse::<i64>().ok()?,
            ),
            _ => return None,
        };
        if h > 23 || m > 59 {
            return None;
        }
        (time, sign * (h * 3_600_000 + m * 60_000))
    };
    let (main, fraction) = match time_part.split_once('.') {
        Some((main, fraction)) => (main, Some(fraction)),
        None => (time_part, None),
    };
    let mut parts = main.split(':');
    let hour: u32 = parts.next()?.parse().ok()?;
    let minute: u32 = parts.next()?.parse().ok()?;
    let second: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let millis = match fraction {
        None => 0,
        Some(fraction) => {
            if fraction.is_empty() || !fraction.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let mut padded: String = fraction.chars().take(3).collect();
            while padded.len() < 3 {
                padded.push('0');
            }
            padded.parse::<u32>().ok()?
        }
    };
    let utc = civil_to_ms(year, month, day, hour, minute, second, millis)?;
    Some(utc - offset_ms)
}

/// Parses a timestamp accepted by the analytics API: unix milliseconds or RFC 3339 UTC.
pub fn parse_timestamp_ms(text: &str) -> Option<i64> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if let Ok(ms) = text.parse::<i64>() {
        return Some(ms);
    }
    parse_rfc3339_ms(text)
}

// ---------------------------------------------------------------------------
// Rollup maintenance (called inside the insert_request transaction)
// ---------------------------------------------------------------------------

fn upsert_request_rollup_conn(conn: &Connection, request: &RequestRow) -> Result<()> {
    let hour = hour_key(request.started_at);
    let model = request.model.as_deref().unwrap_or("");
    let error_code = request.error_code.as_deref().unwrap_or("");
    let errors = i64::from(!matches!(request.status, RequestStatus::Ok));
    conn.execute(
        "INSERT INTO analytics_requests_hourly
           (hour, model, kind, wire_format, status, error_code, requests, errors,
            tokens_in, tokens_out, cached_tokens_in, cost_nanos, latency_ms_sum,
            latency_ms_max, attempts_sum, tool_rounds_sum)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, ?7, ?8, ?9, ?10, ?11, ?12, ?12, ?13, ?14)
         ON CONFLICT (hour, model, kind, wire_format, status, error_code) DO UPDATE SET
           requests = requests + 1,
           errors = errors + excluded.errors,
           tokens_in = tokens_in + excluded.tokens_in,
           tokens_out = tokens_out + excluded.tokens_out,
           cached_tokens_in = cached_tokens_in + excluded.cached_tokens_in,
           cost_nanos = cost_nanos + excluded.cost_nanos,
           latency_ms_sum = latency_ms_sum + excluded.latency_ms_sum,
           latency_ms_max = MAX(latency_ms_max, excluded.latency_ms_max),
           attempts_sum = attempts_sum + excluded.attempts_sum,
           tool_rounds_sum = tool_rounds_sum + excluded.tool_rounds_sum",
        params![
            hour,
            model,
            request.kind.as_str(),
            request.wire_format.as_str(),
            request.status.as_str(),
            error_code,
            errors,
            request.tokens_in,
            request.tokens_out,
            request.cached_tokens_in,
            cost_nanos(request.cost_usd),
            request.latency_ms,
            request.attempts,
            request.tool_rounds,
        ],
    )?;
    Ok(())
}

#[derive(Default)]
struct AttemptGroup {
    attempts: i64,
    tokens_in: i64,
    tokens_out: i64,
    cached_tokens_in: i64,
    cost_nanos: i64,
    latency_sum: i64,
    latency_max: Option<i64>,
}

type AttemptKey = (String, String, String, String, String, String, String);

fn upsert_attempts_rollup_conn(
    conn: &Connection,
    request_kind: &str,
    attempts: &[AttemptRow],
) -> Result<()> {
    if attempts.is_empty() {
        return Ok(());
    }
    let mut groups: BTreeMap<AttemptKey, AttemptGroup> = BTreeMap::new();
    for attempt in attempts {
        let key: AttemptKey = (
            hour_key(attempt.started_at),
            attempt.kind.as_str().to_string(),
            attempt.plugin_id.clone().unwrap_or_default(),
            attempt.provider_model.clone().unwrap_or_default(),
            attempt.entry.clone().unwrap_or_default(),
            attempt.status.as_str().to_string(),
            attempt.error_code.clone().unwrap_or_default(),
        );
        let group = groups.entry(key).or_default();
        group.attempts += 1;
        group.tokens_in += attempt.tokens_in;
        group.tokens_out += attempt.tokens_out;
        group.cached_tokens_in += attempt.cached_tokens_in;
        group.cost_nanos += cost_nanos(attempt.cost_usd);
        group.latency_sum += attempt.latency_ms;
        group.latency_max = Some(match group.latency_max {
            Some(current) => current.max(attempt.latency_ms),
            None => attempt.latency_ms,
        });
    }
    for (key, group) in groups {
        conn.execute(
            "INSERT INTO analytics_attempts_hourly
               (hour, kind, plugin_id, provider_model, entry, status, error_code, request_kind,
                attempts, requests, tokens_in, tokens_out, cached_tokens_in, cost_nanos,
                latency_ms_sum, latency_ms_max)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 1, ?10, ?11, ?12, ?13, ?14, ?15)
             ON CONFLICT (hour, kind, plugin_id, provider_model, entry, status, error_code,
                          request_kind) DO UPDATE SET
               attempts = attempts + excluded.attempts,
               requests = requests + excluded.requests,
               tokens_in = tokens_in + excluded.tokens_in,
               tokens_out = tokens_out + excluded.tokens_out,
               cached_tokens_in = cached_tokens_in + excluded.cached_tokens_in,
               cost_nanos = cost_nanos + excluded.cost_nanos,
               latency_ms_sum = latency_ms_sum + excluded.latency_ms_sum,
               latency_ms_max = MAX(latency_ms_max, excluded.latency_ms_max)",
            params![
                key.0,
                key.1,
                key.2,
                key.3,
                key.4,
                key.5,
                key.6,
                request_kind,
                group.attempts,
                group.tokens_in,
                group.tokens_out,
                group.cached_tokens_in,
                group.cost_nanos,
                group.latency_sum,
                group.latency_max.unwrap_or(0),
            ],
        )?;
    }
    Ok(())
}

pub(crate) fn upsert_request_rollup(conn: &Connection, request: &RequestRow) -> Result<()> {
    upsert_request_rollup_conn(conn, request)
}

pub(crate) fn upsert_attempts_rollup(
    conn: &Connection,
    request_kind: &str,
    attempts: &[AttemptRow],
) -> Result<()> {
    upsert_attempts_rollup_conn(conn, request_kind, attempts)
}

// ---------------------------------------------------------------------------
// Query builder
// ---------------------------------------------------------------------------

/// Which fact table the query reads (`requests` or `attempts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnalyticsSource {
    Requests,
    Attempts,
}

impl AnalyticsSource {
    pub fn as_str(self) -> &'static str {
        match self {
            AnalyticsSource::Requests => "requests",
            AnalyticsSource::Attempts => "attempts",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "requests" => Some(AnalyticsSource::Requests),
            "attempts" => Some(AnalyticsSource::Attempts),
            _ => None,
        }
    }

    fn dims(self) -> &'static [&'static str] {
        match self {
            AnalyticsSource::Requests => &["model", "kind", "status", "wire_format", "error_code"],
            AnalyticsSource::Attempts => &[
                "plugin_id",
                "provider_model",
                "entry",
                "kind",
                "status",
                "error_code",
                "request_kind",
            ],
        }
    }
}

/// Time bucket granularity (`none` returns one row per group).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnalyticsBucket {
    None,
    Hour,
    Day,
    Week,
    Month,
}

impl AnalyticsBucket {
    pub fn as_str(self) -> &'static str {
        match self {
            AnalyticsBucket::None => "none",
            AnalyticsBucket::Hour => "hour",
            AnalyticsBucket::Day => "day",
            AnalyticsBucket::Week => "week",
            AnalyticsBucket::Month => "month",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "none" => Some(AnalyticsBucket::None),
            "hour" => Some(AnalyticsBucket::Hour),
            "day" => Some(AnalyticsBucket::Day),
            "week" => Some(AnalyticsBucket::Week),
            "month" => Some(AnalyticsBucket::Month),
            _ => None,
        }
    }
}

/// Sort direction for `order_by`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortOrder {
    Asc,
    Desc,
}

impl SortOrder {
    pub fn as_str(self) -> &'static str {
        match self {
            SortOrder::Asc => "asc",
            SortOrder::Desc => "desc",
        }
    }
}

/// Raw string arguments as received from REST query params or MCP JSON.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AnalyticsInput {
    pub source: Option<String>,
    pub range: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub bucket: Option<String>,
    pub group_by: Option<String>,
    pub order_by: Option<String>,
    pub order: Option<String>,
    pub limit: Option<i64>,
    pub percentiles: Option<String>,
    pub model: Option<String>,
    pub kind: Option<String>,
    pub request_kind: Option<String>,
    pub status: Option<String>,
    pub wire_format: Option<String>,
    pub error_code: Option<String>,
    pub plugin_id: Option<String>,
    pub provider: Option<String>,
    pub provider_model: Option<String>,
    pub entry: Option<String>,
}

/// A validated analytics query (whitelisted dimensions, filters and order keys only).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnalyticsQuery {
    pub source: AnalyticsSource,
    pub from_ms: i64,
    pub to_ms: i64,
    pub bucket: AnalyticsBucket,
    pub group_by: Vec<String>,
    /// Canonical filter field and comma-separated OR values.
    pub filters: Vec<(String, Vec<String>)>,
    pub order_by: String,
    pub order: SortOrder,
    pub limit: i64,
    pub percentiles: Vec<u8>,
}

/// Errors from parsing or executing an analytics query.
#[derive(Debug, thiserror::Error)]
pub enum AnalyticsError {
    #[error("{message}")]
    Invalid { field: String, message: String },
    #[error("analytics query exceeded the {ANALYTICS_QUERY_TIMEOUT_MS} ms deadline")]
    Timeout,
    #[error(transparent)]
    Store(#[from] StoreError),
}

fn invalid(field: &str, message: impl Into<String>) -> AnalyticsError {
    AnalyticsError::Invalid {
        field: field.to_string(),
        message: message.into(),
    }
}

const ORDER_KEYS: &[&str] = &[
    "bucket_start",
    "requests",
    "errors",
    "error_rate",
    "tokens_in",
    "tokens_out",
    "cached_tokens_in",
    "cost_usd",
    "latency_ms_avg",
    "latency_ms_max",
];

fn dim_allowed(source: AnalyticsSource, dim: &str) -> bool {
    source.dims().contains(&dim)
}

fn parse_list(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
}

impl AnalyticsQuery {
    /// Parses and validates the raw arguments; `now_ms` anchors `to`/`range` defaults.
    pub fn parse(input: &AnalyticsInput, now_ms: i64) -> std::result::Result<Self, AnalyticsError> {
        let source = match input.source.as_deref() {
            None => AnalyticsSource::Requests,
            Some(text) => AnalyticsSource::parse(text.trim()).ok_or_else(|| {
                invalid(
                    "source",
                    format!("`source` must be requests or attempts, got {text:?}"),
                )
            })?,
        };

        let bucket = match input.bucket.as_deref() {
            None => AnalyticsBucket::None,
            Some(text) => AnalyticsBucket::parse(text.trim()).ok_or_else(|| {
                invalid(
                    "bucket",
                    format!("`bucket` must be none, hour, day, week or month, got {text:?}"),
                )
            })?,
        };

        let to_ms = match input.to.as_deref() {
            None => now_ms,
            Some(text) => parse_timestamp_ms(text).ok_or_else(|| {
                invalid(
                    "to",
                    format!("`to` must be RFC 3339 or unix ms, got {text:?}"),
                )
            })?,
        };

        let from_ms = match input.from.as_deref() {
            Some(text) => parse_timestamp_ms(text).ok_or_else(|| {
                invalid(
                    "from",
                    format!("`from` must be RFC 3339 or unix ms, got {text:?}"),
                )
            })?,
            None => {
                let range = input.range.as_deref().unwrap_or("30d").trim();
                match range {
                    "all" => 0,
                    "24h" | "7d" | "30d" | "90d" => {
                        let span_ms = match range {
                            "24h" => 24 * 3_600_000,
                            "7d" => 7 * DAY_MS,
                            "30d" => 30 * DAY_MS,
                            _ => 90 * DAY_MS,
                        };
                        to_ms.saturating_sub(span_ms)
                    }
                    other => {
                        return Err(invalid(
                            "range",
                            format!("`range` must be 24h, 7d, 30d, 90d or all, got {other:?}"),
                        ));
                    }
                }
            }
        };

        let mut group_by: Vec<String> = Vec::new();
        if let Some(text) = &input.group_by {
            for dim in parse_list(text) {
                if !dim_allowed(source, &dim) {
                    return Err(invalid(
                        "group_by",
                        format!("unsupported group_by dimension {dim:?} for source {source:?}"),
                    ));
                }
                if group_by.contains(&dim) {
                    return Err(invalid(
                        "group_by",
                        format!("duplicate group_by dimension {dim:?}"),
                    ));
                }
                group_by.push(dim);
                if group_by.len() > 2 {
                    return Err(invalid(
                        "group_by",
                        "group_by accepts at most two dimensions",
                    ));
                }
            }
        }

        let raw_filters: [(&str, Option<&str>); 10] = [
            ("model", input.model.as_deref()),
            ("kind", input.kind.as_deref()),
            ("request_kind", input.request_kind.as_deref()),
            ("status", input.status.as_deref()),
            ("wire_format", input.wire_format.as_deref()),
            ("error_code", input.error_code.as_deref()),
            ("plugin_id", input.plugin_id.as_deref()),
            ("provider", input.provider.as_deref()),
            ("provider_model", input.provider_model.as_deref()),
            ("entry", input.entry.as_deref()),
        ];
        let mut filters: Vec<(String, Vec<String>)> = Vec::new();
        for (name, value) in raw_filters {
            let Some(value) = value else { continue };
            let values = parse_list(value);
            if values.is_empty() {
                continue;
            }
            let canonical = if name == "provider" {
                "plugin_id"
            } else {
                name
            };
            if !dim_allowed(source, canonical) {
                return Err(invalid(
                    name,
                    format!("filter `{name}` is not supported for source {source:?}"),
                ));
            }
            if let Some(existing) = filters.iter_mut().find(|(field, _)| field == canonical) {
                existing.1.extend(values);
            } else {
                filters.push((canonical.to_string(), values));
            }
        }

        let order_by = match input.order_by.as_deref() {
            None => {
                if bucket == AnalyticsBucket::None {
                    "cost_usd".to_string()
                } else {
                    "bucket_start".to_string()
                }
            }
            Some(text) => {
                let key = text.trim();
                if !ORDER_KEYS.contains(&key) {
                    return Err(invalid("order_by", format!("unsupported order_by {key:?}")));
                }
                key.to_string()
            }
        };
        let order = match input.order.as_deref() {
            None => {
                if order_by == "bucket_start" {
                    SortOrder::Asc
                } else {
                    SortOrder::Desc
                }
            }
            Some(text) => match text.trim() {
                "asc" => SortOrder::Asc,
                "desc" => SortOrder::Desc,
                other => {
                    return Err(invalid(
                        "order",
                        format!("`order` must be asc or desc, got {other:?}"),
                    ));
                }
            },
        };

        let limit = match input.limit {
            None => ANALYTICS_DEFAULT_LIMIT,
            Some(value) => {
                if !(1..=ANALYTICS_MAX_LIMIT).contains(&value) {
                    return Err(invalid(
                        "limit",
                        format!("`limit` must be between 1 and {ANALYTICS_MAX_LIMIT}, got {value}"),
                    ));
                }
                value
            }
        };

        let mut percentiles: Vec<u8> = Vec::new();
        if let Some(text) = &input.percentiles {
            for token in parse_list(text) {
                let percentile = match token.as_str() {
                    "p50" => 50,
                    "p95" => 95,
                    "p99" => 99,
                    _ => {
                        return Err(invalid(
                            "percentiles",
                            format!("unknown percentile {token:?} (allowed: p50, p95, p99)"),
                        ));
                    }
                };
                if !percentiles.contains(&percentile) {
                    percentiles.push(percentile);
                }
            }
            percentiles.sort_unstable();
        }
        if source == AnalyticsSource::Attempts && !percentiles.is_empty() {
            return Err(invalid(
                "percentiles",
                "`percentiles` is only supported for source=requests",
            ));
        }

        Ok(Self {
            source,
            from_ms,
            to_ms,
            bucket,
            group_by,
            filters,
            order_by,
            order,
            limit,
            percentiles,
        })
    }
}

/// Aggregated metrics of one analytics row or of the totals object.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AnalyticsMetrics {
    pub requests: i64,
    /// Present only for `source = attempts`.
    pub attempts: Option<i64>,
    pub errors: i64,
    pub error_rate: f64,
    pub tokens_in: i64,
    pub tokens_out: i64,
    pub cached_tokens_in: i64,
    pub cost_usd: f64,
    pub latency_ms_avg: Option<f64>,
    pub latency_ms_max: Option<i64>,
    /// Requests percentiles (`50`, `95`, `99`) when requested; `Some(None)` = missing
    /// from the raw window.
    pub percentiles: BTreeMap<u8, Option<f64>>,
}

/// One flat analytics row: `bucket_start` when bucketed plus the `group_by` dims
/// (`""` already mapped to `None`) and its metrics.
#[derive(Debug, Clone, PartialEq)]
pub struct AnalyticsRow {
    pub bucket_start: Option<String>,
    pub dims: Vec<Option<String>>,
    pub metrics: AnalyticsMetrics,
}

/// Complete analytics response payload (JSON shape in `control::analytics`).
#[derive(Debug, Clone, PartialEq)]
pub struct AnalyticsReport {
    pub source: AnalyticsSource,
    pub from_ms: i64,
    pub to_ms: i64,
    pub bucket: AnalyticsBucket,
    pub group_by: Vec<String>,
    pub totals: AnalyticsMetrics,
    pub rows: Vec<AnalyticsRow>,
    pub truncated: bool,
    pub generated_at_ms: i64,
    pub percentiles: Vec<u8>,
}

fn round_dp(value: f64, decimals: i32) -> f64 {
    let factor = 10f64.powi(decimals);
    let rounded = (value * factor).round() / factor;
    if rounded == 0.0 { 0.0 } else { rounded }
}

struct Sums {
    requests: i64,
    attempts: i64,
    errors: i64,
    tokens_in: i64,
    tokens_out: i64,
    cached_tokens_in: i64,
    cost_nanos: i64,
    latency_sum: i64,
    latency_max: Option<i64>,
}

fn metrics_from_sums(sums: &Sums, source: AnalyticsSource) -> AnalyticsMetrics {
    let denominator = match source {
        AnalyticsSource::Requests => sums.requests,
        AnalyticsSource::Attempts => sums.attempts,
    };
    let error_rate = if denominator > 0 {
        round_dp(sums.errors as f64 / denominator as f64, 6)
    } else {
        0.0
    };
    let latency_ms_avg = if denominator > 0 {
        Some(round_dp(sums.latency_sum as f64 / denominator as f64, 1))
    } else {
        None
    };
    let cost_usd = sums.cost_nanos as f64 / 1_000_000_000.0;
    AnalyticsMetrics {
        requests: sums.requests,
        attempts: (source == AnalyticsSource::Attempts).then_some(sums.attempts),
        errors: sums.errors,
        error_rate,
        tokens_in: sums.tokens_in,
        tokens_out: sums.tokens_out,
        cached_tokens_in: sums.cached_tokens_in,
        cost_usd,
        latency_ms_avg,
        latency_ms_max: sums.latency_max,
        percentiles: BTreeMap::new(),
    }
}

/// SQL table and aggregate expressions for one source.
struct SourceSql {
    table: &'static str,
    requests: &'static str,
    attempts: &'static str,
    errors: &'static str,
    denominator: &'static str,
}

fn source_sql(source: AnalyticsSource) -> SourceSql {
    match source {
        AnalyticsSource::Requests => SourceSql {
            table: "analytics_requests_hourly",
            requests: "COALESCE(SUM(requests), 0)",
            attempts: "0",
            errors: "COALESCE(SUM(errors), 0)",
            denominator: "COALESCE(SUM(requests), 0)",
        },
        AnalyticsSource::Attempts => SourceSql {
            table: "analytics_attempts_hourly",
            requests: "COALESCE(SUM(requests), 0)",
            attempts: "COALESCE(SUM(attempts), 0)",
            errors: "COALESCE(SUM(CASE WHEN status != 'ok' THEN attempts ELSE 0 END), 0)",
            denominator: "COALESCE(SUM(attempts), 0)",
        },
    }
}

fn sum_columns(sql: &SourceSql) -> String {
    format!(
        "{}, {}, {}, COALESCE(SUM(tokens_in), 0), COALESCE(SUM(tokens_out), 0), \
         COALESCE(SUM(cached_tokens_in), 0), COALESCE(SUM(cost_nanos), 0), \
         COALESCE(SUM(latency_ms_sum), 0), MAX(latency_ms_max)",
        sql.requests, sql.attempts, sql.errors
    )
}

fn filter_where(query: &AnalyticsQuery, base: &str) -> (String, Vec<Value>) {
    let mut where_sql = base.to_string();
    let mut args: Vec<Value> = Vec::new();
    for (field, values) in &query.filters {
        let placeholders = vec!["?"; values.len()].join(", ");
        where_sql.push_str(&format!(" AND {field} IN ({placeholders})"));
        for value in values {
            args.push(Value::Text(value.clone()));
        }
    }
    (where_sql, args)
}

fn rollup_where(query: &AnalyticsQuery) -> (String, Vec<Value>) {
    let from_hour = hour_key(query.from_ms);
    let last_hour = hour_key(query.to_ms.saturating_sub(1));
    let (where_sql, mut args) = filter_where(query, "hour >= ? AND hour <= ?");
    // The two time placeholders come first in the SQL string, so bind them first.
    let mut bound = vec![Value::Text(from_hour), Value::Text(last_hour)];
    bound.append(&mut args);
    (where_sql, bound)
}

fn bucket_group_expr(bucket: AnalyticsBucket) -> &'static str {
    match bucket {
        AnalyticsBucket::None => "",
        AnalyticsBucket::Hour => "hour",
        AnalyticsBucket::Day => "substr(hour, 1, 10)",
        AnalyticsBucket::Week => "date(hour, 'weekday 0', '-6 days')",
        AnalyticsBucket::Month => "substr(hour, 1, 7) || '-01'",
    }
}

fn bucket_iso(bucket: AnalyticsBucket, raw: &str) -> String {
    match bucket {
        AnalyticsBucket::Hour if raw.len() >= 13 => format!("{}:00:00.000Z", &raw[..13]),
        AnalyticsBucket::None => raw.to_string(),
        _ => format!("{raw}T00:00:00.000Z"),
    }
}

fn raw_bucket_expr(bucket: AnalyticsBucket) -> &'static str {
    match bucket {
        AnalyticsBucket::None => "",
        AnalyticsBucket::Hour => "strftime('%Y-%m-%dT%H:00Z', started_at / 1000, 'unixepoch')",
        AnalyticsBucket::Day => "strftime('%Y-%m-%d', started_at / 1000, 'unixepoch')",
        AnalyticsBucket::Week => "date(started_at / 1000, 'unixepoch', 'weekday 0', '-6 days')",
        AnalyticsBucket::Month => "strftime('%Y-%m', started_at / 1000, 'unixepoch') || '-01'",
    }
}

fn order_expr(query: &AnalyticsQuery, sql: &SourceSql) -> String {
    match query.order_by.as_str() {
        "bucket_start" => {
            if query.bucket == AnalyticsBucket::None {
                "NULL".to_string()
            } else {
                "bucket_key".to_string()
            }
        }
        "requests" => sql.requests.to_string(),
        "errors" => sql.errors.to_string(),
        "error_rate" => format!(
            "COALESCE(ROUND(({errors}) * 1.0 / NULLIF(({denom}), 0), 6), 0.0)",
            errors = sql.errors,
            denom = sql.denominator
        ),
        "tokens_in" => "COALESCE(SUM(tokens_in), 0)".to_string(),
        "tokens_out" => "COALESCE(SUM(tokens_out), 0)".to_string(),
        "cached_tokens_in" => "COALESCE(SUM(cached_tokens_in), 0)".to_string(),
        "cost_usd" => "COALESCE(SUM(cost_nanos), 0)".to_string(),
        "latency_ms_avg" => format!(
            "CASE WHEN ({denom}) > 0 THEN SUM(latency_ms_sum) * 1.0 / ({denom}) ELSE NULL END",
            denom = sql.denominator
        ),
        "latency_ms_max" => "MAX(latency_ms_max)".to_string(),
        _ => "COALESCE(SUM(cost_nanos), 0)".to_string(),
    }
}

impl Db {
    fn analytics_error(error: rusqlite::Error) -> AnalyticsError {
        let interrupted = matches!(
            &error,
            rusqlite::Error::SqliteFailure(err, _)
                if matches!(
                    err.code,
                    rusqlite::ffi::ErrorCode::OperationInterrupted
                        | rusqlite::ffi::ErrorCode::OperationAborted
                )
        );
        if interrupted {
            AnalyticsError::Timeout
        } else {
            AnalyticsError::Store(StoreError::Sqlite(error))
        }
    }

    /// Executes a validated analytics query on the dedicated read-only WAL reader
    /// connection with the 3 s deadline (D251).
    pub fn analytics_query(
        &self,
        query: &AnalyticsQuery,
    ) -> std::result::Result<AnalyticsReport, AnalyticsError> {
        self.analytics_query_with_deadline(query, ANALYTICS_QUERY_TIMEOUT_MS)
    }

    /// Same as `analytics_query` with an explicit deadline (milliseconds); tests use a
    /// tiny deadline to exercise the interrupt path.
    pub fn analytics_query_with_deadline(
        &self,
        query: &AnalyticsQuery,
        deadline_ms: u64,
    ) -> std::result::Result<AnalyticsReport, AnalyticsError> {
        let started = Instant::now();
        let deadline = Duration::from_millis(deadline_ms);
        // M3: bound reader acquisition by the query deadline (no unbounded mutex queueing);
        // the reader is shared with every other analytics query in this process.
        let conn = loop {
            if started.elapsed() >= deadline {
                return Err(AnalyticsError::Timeout);
            }
            match self.reader_mutex().try_lock() {
                Ok(conn) => break conn,
                Err(std::sync::TryLockError::Poisoned(poisoned)) => break poisoned.into_inner(),
                Err(std::sync::TryLockError::WouldBlock) => {
                    let remaining = deadline.saturating_sub(started.elapsed());
                    if remaining.is_zero() {
                        return Err(AnalyticsError::Timeout);
                    }
                    std::thread::sleep(remaining.min(Duration::from_millis(2)));
                }
            }
        };
        let mut conn = conn;
        conn.progress_handler(1_000, Some(move || started.elapsed() >= deadline))
            .map_err(Self::analytics_error)?;
        let result = run_query(&conn, query);
        let _ = conn.progress_handler(0, None::<fn() -> bool>);
        result
    }
}

fn read_sums(row: &rusqlite::Row<'_>, offset: usize) -> rusqlite::Result<Sums> {
    Ok(Sums {
        requests: row.get(offset)?,
        attempts: row.get(offset + 1)?,
        errors: row.get(offset + 2)?,
        tokens_in: row.get(offset + 3)?,
        tokens_out: row.get(offset + 4)?,
        cached_tokens_in: row.get(offset + 5)?,
        cost_nanos: row.get(offset + 6)?,
        latency_sum: row.get(offset + 7)?,
        latency_max: row.get(offset + 8)?,
    })
}

fn run_query(
    conn: &Connection,
    query: &AnalyticsQuery,
) -> std::result::Result<AnalyticsReport, AnalyticsError> {
    let sql = source_sql(query.source);
    let (where_sql, where_args) = rollup_where(query);

    let totals_sql = format!(
        "SELECT {} FROM {} WHERE {}",
        sum_columns(&sql),
        sql.table,
        where_sql
    );
    let totals_sums = conn
        .query_row(
            &totals_sql,
            rusqlite::params_from_iter(where_args.iter().cloned()),
            |row| read_sums(row, 0),
        )
        .map_err(Db::analytics_error)?;
    let mut totals = metrics_from_sums(&totals_sums, query.source);

    let mut select_parts: Vec<String> = Vec::new();
    let mut group_parts: Vec<String> = Vec::new();
    if query.bucket != AnalyticsBucket::None {
        select_parts.push(format!("{} AS bucket_key", bucket_group_expr(query.bucket)));
        group_parts.push("1".to_string());
    }
    for (index, dim) in query.group_by.iter().enumerate() {
        select_parts.push(format!("{dim} AS dim_{index}"));
        group_parts.push((select_parts.len()).to_string());
    }
    let metrics_offset = select_parts.len();
    select_parts.push(sum_columns(&sql));

    let mut rows_sql = format!(
        "SELECT {} FROM {} WHERE {}",
        select_parts.join(", "),
        sql.table,
        where_sql
    );
    if !group_parts.is_empty() {
        rows_sql.push_str(&format!(" GROUP BY {}", group_parts.join(", ")));
    }
    let direction = match query.order {
        SortOrder::Asc => "ASC",
        SortOrder::Desc => "DESC",
    };
    let mut order_parts: Vec<String> = vec![format!("{} {}", order_expr(query, &sql), direction)];
    let mut tie_break: Vec<String> = Vec::new();
    if query.bucket != AnalyticsBucket::None {
        tie_break.push("bucket_key ASC".to_string());
    }
    for (index, dim) in query.group_by.iter().enumerate() {
        tie_break.push(format!("dim_{index} ASC"));
        let _ = dim;
    }
    for part in tie_break {
        if !order_parts
            .iter()
            .any(|existing| existing.starts_with(&part[..part.len() - 4]))
        {
            order_parts.push(part);
        }
    }
    rows_sql.push_str(&format!(" ORDER BY {}", order_parts.join(", ")));
    rows_sql.push_str(" LIMIT ?");
    let mut rows_args = where_args.clone();
    rows_args.push(Value::Integer(query.limit.saturating_add(1)));

    let mut stmt = conn.prepare(&rows_sql).map_err(Db::analytics_error)?;
    let mut raw_rows: Vec<(Option<String>, Vec<String>, AnalyticsMetrics)> = {
        let mapped = stmt
            .query_map(
                rusqlite::params_from_iter(rows_args.iter().cloned()),
                |row| {
                    let mut column = 0;
                    let bucket_raw: Option<String> = if query.bucket != AnalyticsBucket::None {
                        let value: String = row.get(column)?;
                        column += 1;
                        Some(bucket_iso(query.bucket, &value))
                    } else {
                        None
                    };
                    let mut dims_raw = Vec::with_capacity(query.group_by.len());
                    for _ in 0..query.group_by.len() {
                        dims_raw.push(row.get::<_, String>(column)?);
                        column += 1;
                    }
                    let sums = read_sums(row, column)?;
                    Ok((bucket_raw, dims_raw, metrics_from_sums(&sums, query.source)))
                },
            )
            .map_err(Db::analytics_error)?;
        mapped
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Db::analytics_error)?
    };
    let _ = metrics_offset;
    let truncated = raw_rows.len() as i64 > query.limit;
    if truncated {
        raw_rows.truncate(query.limit as usize);
    }

    if !query.percentiles.is_empty() {
        attach_percentiles(conn, query, &where_args, &mut totals, &mut raw_rows)
            .map_err(Db::analytics_error)?;
    }

    // L8 (review-user): no group_by and no bucket with zero matching requests (and zero
    // attempts for source=attempts) has no row; `totals` still carries the zeros.
    if query.bucket == AnalyticsBucket::None
        && query.group_by.is_empty()
        && totals.requests == 0
        && (query.source != AnalyticsSource::Attempts || totals.attempts.unwrap_or(0) == 0)
    {
        raw_rows.clear();
    }

    let rows = raw_rows
        .into_iter()
        .map(|(bucket_start, dims_raw, metrics)| AnalyticsRow {
            bucket_start,
            dims: dims_raw
                .into_iter()
                .map(|value| if value.is_empty() { None } else { Some(value) })
                .collect(),
            metrics,
        })
        .collect();

    Ok(AnalyticsReport {
        source: query.source,
        from_ms: query.from_ms,
        to_ms: query.to_ms,
        bucket: query.bucket,
        group_by: query.group_by.clone(),
        totals,
        rows,
        truncated,
        generated_at_ms: now_ms(),
        percentiles: query.percentiles.clone(),
    })
}

fn percentile_select(percentiles: &[u8]) -> String {
    percentiles
        .iter()
        .map(|p| format!("r_percentile(latency_ms, {p}.0)"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// M3: raw percentile scans are bounded to the last 30 days of the requested range
/// (older rows -- or ranges wider than 30 days -- contribute null percentiles; the
/// rollup metrics still cover the full range).
pub const PERCENTILE_WINDOW_MS: i64 = 30 * 86_400_000;
/// M3: cap on values collected per percentile aggregate (above it the percentile is null).
pub const PERCENTILE_MAX_VALUES: usize = 1_000_000;

fn percentile_where(query: &AnalyticsQuery, args: &mut Vec<Value>) -> String {
    let from_ms = query
        .from_ms
        .max(query.to_ms.saturating_sub(PERCENTILE_WINDOW_MS));
    let mut clauses = vec![
        "started_at >= ?".to_string(),
        "started_at < ?".to_string(),
        "status = 'ok'".to_string(),
    ];
    args.push(Value::Integer(from_ms));
    args.push(Value::Integer(query.to_ms));
    for (field, values) in &query.filters {
        let placeholders = vec!["?"; values.len()].join(", ");
        clauses.push(format!("{field} IN ({placeholders})"));
        for value in values {
            args.push(Value::Text(value.clone()));
        }
    }
    clauses.join(" AND ")
}

fn attach_percentiles(
    conn: &Connection,
    query: &AnalyticsQuery,
    _rollup_args: &[Value],
    totals: &mut AnalyticsMetrics,
    rows: &mut [(Option<String>, Vec<String>, AnalyticsMetrics)],
) -> rusqlite::Result<()> {
    // Totals percentiles over the raw requests table (status = 'ok').
    let mut args: Vec<Value> = Vec::new();
    let where_sql = percentile_where(query, &mut args);
    let sql = format!(
        "SELECT {} FROM requests WHERE {where_sql}",
        percentile_select(&query.percentiles)
    );
    let values: Vec<Option<f64>> = conn.query_row(
        &sql,
        rusqlite::params_from_iter(args.iter().cloned()),
        |row| {
            let mut out = Vec::with_capacity(query.percentiles.len());
            for index in 0..query.percentiles.len() {
                out.push(row.get::<_, Option<f64>>(index)?);
            }
            Ok(out)
        },
    )?;
    for (p, value) in query.percentiles.iter().zip(values) {
        totals.percentiles.insert(*p, value);
    }

    // Grouped row percentiles, matched to the rollup rows by (bucket, dims).
    let mut select_parts: Vec<String> = Vec::new();
    let mut group_parts: Vec<String> = Vec::new();
    if query.bucket != AnalyticsBucket::None {
        select_parts.push(format!("{} AS bucket_key", raw_bucket_expr(query.bucket)));
        group_parts.push("1".to_string());
    }
    for (index, dim) in query.group_by.iter().enumerate() {
        select_parts.push(format!("COALESCE({dim}, '') AS dim_{index}"));
        group_parts.push((select_parts.len()).to_string());
    }
    select_parts.push(percentile_select(&query.percentiles));
    let mut rows_sql = format!(
        "SELECT {} FROM requests WHERE {where_sql}",
        select_parts.join(", ")
    );
    if !group_parts.is_empty() {
        rows_sql.push_str(&format!(" GROUP BY {}", group_parts.join(", ")));
    }
    type PercentileRowKey = (Option<String>, Vec<String>);
    let mut map: BTreeMap<PercentileRowKey, Vec<Option<f64>>> = BTreeMap::new();
    let mut stmt = conn.prepare(&rows_sql)?;
    let mapped = stmt.query_map(rusqlite::params_from_iter(args.iter().cloned()), |row| {
        let mut column = 0;
        let bucket: Option<String> = if query.bucket != AnalyticsBucket::None {
            let raw: String = row.get(column)?;
            column += 1;
            Some(bucket_iso(query.bucket, &raw))
        } else {
            None
        };
        let mut dims = Vec::with_capacity(query.group_by.len());
        for _ in 0..query.group_by.len() {
            dims.push(row.get::<_, String>(column)?);
            column += 1;
        }
        let mut values = Vec::with_capacity(query.percentiles.len());
        for index in 0..query.percentiles.len() {
            values.push(row.get::<_, Option<f64>>(column + index)?);
        }
        Ok(((bucket, dims), values))
    })?;
    for entry in mapped {
        let (key, values) = entry?;
        map.insert(key, values);
    }
    for (bucket, dims, metrics) in rows.iter_mut() {
        let key = (bucket.clone(), dims.clone());
        let values = map.get(&key);
        for (index, p) in query.percentiles.iter().enumerate() {
            metrics.percentiles.insert(
                *p,
                values.and_then(|values| values.get(index).copied().flatten()),
            );
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Percentile aggregate (Rust, registered per connection)
// ---------------------------------------------------------------------------

/// Nearest-rank percentile aggregate: `r_percentile(value, P)` where `P` is 0..=100.
/// Returns the value at ordinal `ceil(P/100 * N)` (1-indexed), clamped to `1..=N`.
pub(crate) struct PercentileAgg;

struct PercentileState {
    values: Vec<i64>,
    percentile: f64,
    overflow: bool,
}

impl Aggregate<PercentileState, Option<f64>> for PercentileAgg {
    fn init(&self, _ctx: &mut Context<'_>) -> rusqlite::Result<PercentileState> {
        Ok(PercentileState {
            values: Vec::new(),
            percentile: 0.0,
            overflow: false,
        })
    }

    fn step(&self, ctx: &mut Context<'_>, state: &mut PercentileState) -> rusqlite::Result<()> {
        state.percentile = ctx.get::<f64>(1)?;
        if let Some(value) = ctx.get::<Option<i64>>(0)? {
            if state.values.len() < PERCENTILE_MAX_VALUES {
                state.values.push(value);
            } else {
                state.overflow = true;
            }
        }
        Ok(())
    }

    fn finalize(
        &self,
        _ctx: &mut Context<'_>,
        state: Option<PercentileState>,
    ) -> rusqlite::Result<Option<f64>> {
        let Some(mut state) = state else {
            return Ok(None);
        };
        if state.values.is_empty() || state.overflow {
            return Ok(None);
        }
        state.values.sort_unstable();
        let n = state.values.len();
        let percentile = state.percentile.clamp(0.0, 100.0);
        let rank = ((percentile / 100.0) * n as f64).ceil() as usize;
        let ordinal = rank.clamp(1, n) - 1;
        Ok(Some(state.values[ordinal] as f64))
    }
}

/// Registers the analytics SQL functions on a connection (the dedicated reader).
pub(crate) fn register_functions(conn: &Connection) -> Result<()> {
    conn.create_aggregate_function(
        c"r_percentile",
        2,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        PercentileAgg,
    )?;
    Ok(())
}

#[allow(
    clippy::field_reassign_with_default,
    clippy::too_many_arguments,
    clippy::let_and_return
)]
#[cfg(test)]
mod tests {
    use super::*;
    use atomic_router_shared::surface::{
        AttemptKind, AttemptStatus, RequestKind, RequestStatus, WireFormat,
    };
    use rusqlite::Connection;
    use std::sync::Arc;

    fn open_db() -> (tempfile::TempDir, Db) {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Db::open(&dir.path().join("router.sqlite3")).expect("db");
        (dir, db)
    }

    fn request(
        id: &str,
        started_at: i64,
        model: Option<&str>,
        status: RequestStatus,
        cost: f64,
    ) -> RequestRow {
        RequestRow {
            id: id.to_string(),
            started_at,
            finished_at: started_at + 100,
            kind: RequestKind::Chat,
            wire_format: WireFormat::OpenaiChat,
            model: model.map(str::to_string),
            status,
            http_status: Some(if status == RequestStatus::Ok {
                200
            } else {
                500
            }),
            latency_ms: 100,
            tokens_in: 10,
            tokens_out: 5,
            cached_tokens_in: 2,
            cost_usd: cost,
            error_code: if status == RequestStatus::Ok {
                None
            } else {
                Some("upstream_error".to_string())
            },
            error_message: None,
            attempts: 1,
            tool_rounds: 0,
            prompt_tokens_router: None,
            prompt_tokens_merged_tools: None,
            prompt_tokens_client: None,
            media_output: None,
        }
    }

    fn attempt(
        id: &str,
        request_id: &str,
        started_at: i64,
        kind: AttemptKind,
        plugin: Option<&str>,
        provider_model: Option<&str>,
        entry: Option<&str>,
        status: AttemptStatus,
        cost: f64,
    ) -> AttemptRow {
        AttemptRow {
            id: id.to_string(),
            request_id: request_id.to_string(),
            attempt_index: 0,
            kind,
            plugin_id: plugin.map(str::to_string),
            provider_model: provider_model.map(str::to_string),
            entry: entry.map(str::to_string),
            status,
            http_status: None,
            latency_ms: 40,
            tokens_in: 10,
            tokens_out: 5,
            cached_tokens_in: 2,
            cost_usd: cost,
            usage: None,
            error_code: if status == AttemptStatus::Ok {
                None
            } else {
                Some("upstream_error".to_string())
            },
            error_message: None,
            started_at,
        }
    }

    fn input(from: i64, to: i64) -> AnalyticsInput {
        AnalyticsInput {
            from: Some(from.to_string()),
            to: Some(to.to_string()),
            ..AnalyticsInput::default()
        }
    }

    fn run(db: &Db, input: &AnalyticsInput) -> AnalyticsReport {
        let query = AnalyticsQuery::parse(input, to_ms_now()).expect("query parse");
        db.analytics_query(&query).expect("analytics query")
    }

    fn to_ms_now() -> i64 {
        now_ms()
    }

    // --- time helpers ---------------------------------------------------------

    #[test]
    fn time_helpers_format_and_parse_utc() {
        assert_eq!(format_iso_ms(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(format_iso_ms(1_798_243_200_000), "2026-12-26T00:00:00.000Z");
        assert_eq!(parse_timestamp_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            parse_timestamp_ms("2026-12-26T00:00:00.000Z"),
            Some(1_798_243_200_000)
        );
        assert_eq!(
            parse_timestamp_ms("2026-12-26T01:30:00+01:30"),
            Some(1_798_243_200_000)
        );
        assert_eq!(parse_timestamp_ms("1798243200000"), Some(1_798_243_200_000));
        assert_eq!(parse_timestamp_ms("2026-02-29T00:00:00Z"), None);
        assert_eq!(parse_timestamp_ms("2026-13-01T00:00:00Z"), None);
        assert_eq!(parse_timestamp_ms("2026-12-26T24:00:00Z"), None);
        assert_eq!(parse_timestamp_ms("2026-12-26T00:00:00"), None);
        assert_eq!(parse_timestamp_ms("not a time"), None);
        assert_eq!(hour_key(1_798_243_200_000 + 3_661_000), "2026-12-26T01:00Z");
        assert_eq!(format_iso_ms(-1), "1969-12-31T23:59:59.999Z");
    }

    // --- query builder --------------------------------------------------------

    #[test]
    fn query_builder_defaults_and_validation() {
        let now = 1_800_000_000_000i64;
        let query = AnalyticsQuery::parse(&AnalyticsInput::default(), now).unwrap();
        assert_eq!(query.source, AnalyticsSource::Requests);
        assert_eq!(query.to_ms, now);
        assert_eq!(query.from_ms, now - 30 * DAY_MS);
        assert_eq!(query.bucket, AnalyticsBucket::None);
        assert_eq!(query.order_by, "cost_usd");
        assert_eq!(query.order, SortOrder::Desc);
        assert_eq!(query.limit, 100);

        let mut i = AnalyticsInput::default();
        i.bucket = Some("day".to_string());
        i.range = Some("7d".to_string());
        let query = AnalyticsQuery::parse(&i, now).unwrap();
        assert_eq!(query.from_ms, now - 7 * DAY_MS);
        assert_eq!(query.order_by, "bucket_start");
        assert_eq!(query.order, SortOrder::Asc);

        let mut i = AnalyticsInput::default();
        i.range = Some("all".to_string());
        let query = AnalyticsQuery::parse(&i, now).unwrap();
        assert_eq!(query.from_ms, 0);

        let mut i = AnalyticsInput::default();
        i.range = Some("24h".to_string());
        assert_eq!(
            AnalyticsQuery::parse(&i, now).unwrap().from_ms,
            now - DAY_MS
        );
        i.range = Some("90d".to_string());
        assert_eq!(
            AnalyticsQuery::parse(&i, now).unwrap().from_ms,
            now - 90 * DAY_MS
        );
        i.range = Some("1y".to_string());
        assert_eq!(
            AnalyticsQuery::parse(&i, now).unwrap_err().to_string(),
            "`range` must be 24h, 7d, 30d, 90d or all, got \"1y\""
        );

        // to/from RFC3339 + ms, half-open preserved.
        let mut i = AnalyticsInput::default();
        i.from = Some("2026-12-01T00:00:00Z".to_string());
        i.to = Some("1796256000000".to_string());
        let query = AnalyticsQuery::parse(&i, now).unwrap();
        assert_eq!(query.from_ms, 1_796_083_200_000);
        assert_eq!(query.to_ms, 1_796_256_000_000);

        let mut i = AnalyticsInput::default();
        i.from = Some("bad".to_string());
        let error = AnalyticsQuery::parse(&i, now).unwrap_err();
        assert!(matches!(error, AnalyticsError::Invalid { ref field, .. } if field == "from"));
        let mut i = AnalyticsInput::default();
        i.to = Some("bad".to_string());
        let error = AnalyticsQuery::parse(&i, now).unwrap_err();
        assert!(matches!(error, AnalyticsError::Invalid { ref field, .. } if field == "to"));

        let mut i = AnalyticsInput::default();
        i.source = Some("nope".to_string());
        let error = AnalyticsQuery::parse(&i, now).unwrap_err();
        assert!(matches!(error, AnalyticsError::Invalid { ref field, .. } if field == "source"));

        let mut i = AnalyticsInput::default();
        i.bucket = Some("minute".to_string());
        let error = AnalyticsQuery::parse(&i, now).unwrap_err();
        assert!(matches!(error, AnalyticsError::Invalid { ref field, .. } if field == "bucket"));

        let mut i = AnalyticsInput::default();
        i.limit = Some(0);
        let error = AnalyticsQuery::parse(&i, now).unwrap_err();
        assert!(matches!(error, AnalyticsError::Invalid { ref field, .. } if field == "limit"));
        i.limit = Some(501);
        assert!(AnalyticsQuery::parse(&i, now).is_err());
        i.limit = Some(500);
        assert_eq!(AnalyticsQuery::parse(&i, now).unwrap().limit, 500);

        let mut i = AnalyticsInput::default();
        i.order = Some("sideways".to_string());
        assert!(AnalyticsQuery::parse(&i, now).is_err());
        i.order = None;
        i.order_by = Some("nope".to_string());
        assert!(AnalyticsQuery::parse(&i, now).is_err());
        i.order_by = Some("cost_usd".to_string());
        assert!(AnalyticsQuery::parse(&i, now).is_ok());
        i.order = Some("asc".to_string());
        assert_eq!(
            AnalyticsQuery::parse(&i, now).unwrap().order,
            SortOrder::Asc
        );

        // group_by whitelist + max two dims + duplicates.
        let mut i = AnalyticsInput::default();
        i.group_by = Some("model,kind".to_string());
        assert_eq!(
            AnalyticsQuery::parse(&i, now).unwrap().group_by,
            vec!["model", "kind"]
        );
        i.group_by = Some("model,kind,status".to_string());
        let error = AnalyticsQuery::parse(&i, now).unwrap_err();
        assert!(matches!(error, AnalyticsError::Invalid { ref field, .. } if field == "group_by"));
        i.group_by = Some("plugin_id".to_string());
        let error = AnalyticsQuery::parse(&i, now).unwrap_err();
        assert!(matches!(error, AnalyticsError::Invalid { ref field, .. } if field == "group_by"));
        i.group_by = Some("model,model".to_string());
        assert!(AnalyticsQuery::parse(&i, now).is_err());
        i.source = Some("attempts".to_string());
        i.group_by = Some("plugin_id,provider_model".to_string());
        assert_eq!(
            AnalyticsQuery::parse(&i, now).unwrap().group_by,
            vec!["plugin_id", "provider_model"]
        );
        i.group_by = Some("model".to_string());
        assert!(AnalyticsQuery::parse(&i, now).is_err());

        // filter whitelist per source + provider alias + comma OR.
        let mut i = AnalyticsInput::default();
        i.model = Some("a, b ".to_string());
        i.status = Some("ok".to_string());
        let query = AnalyticsQuery::parse(&i, now).unwrap();
        assert_eq!(
            query.filters,
            vec![
                ("model".to_string(), vec!["a".to_string(), "b".to_string()]),
                ("status".to_string(), vec!["ok".to_string()]),
            ]
        );
        i.request_kind = Some("chat".to_string());
        assert!(AnalyticsQuery::parse(&i, now).is_err());

        let mut i = AnalyticsInput::default();
        i.source = Some("attempts".to_string());
        i.provider = Some("local:a".to_string());
        i.entry = Some("tool_x".to_string());
        let query = AnalyticsQuery::parse(&i, now).unwrap();
        assert_eq!(
            query.filters,
            vec![
                ("plugin_id".to_string(), vec!["local:a".to_string()]),
                ("entry".to_string(), vec!["tool_x".to_string()]),
            ]
        );
        i.provider = None;
        i.plugin_id = Some("local:a".to_string());
        i.provider = Some("local:b".to_string());
        let query = AnalyticsQuery::parse(&i, now).unwrap();
        assert_eq!(
            query.filters[0],
            (
                "plugin_id".to_string(),
                vec!["local:a".to_string(), "local:b".to_string()]
            )
        );
        i.model = Some("m".to_string());
        assert!(AnalyticsQuery::parse(&i, now).is_err());

        // percentiles.
        let mut i = AnalyticsInput::default();
        i.percentiles = Some("p99,p50,p95,p50".to_string());
        let query = AnalyticsQuery::parse(&i, now).unwrap();
        assert_eq!(query.percentiles, vec![50, 95, 99]);
        i.percentiles = Some("p90".to_string());
        assert!(AnalyticsQuery::parse(&i, now).is_err());
        i.percentiles = Some("p95".to_string());
        i.source = Some("attempts".to_string());
        let error = AnalyticsQuery::parse(&i, now).unwrap_err();
        assert!(
            matches!(error, AnalyticsError::Invalid { ref field, .. } if field == "percentiles")
        );
    }

    // --- rollup correctness ---------------------------------------------------

    fn seed_mixed(db: &Db) {
        let hour = 3_600_000i64;
        let base = 1_798_243_200_000i64; // 2026-12-26T00:00:00Z (Saturday)
        // Request 1: ok, two attempts (failed failover + ok), one nested tool attempt.
        let mut r1 = request("r1", base + 1000, Some("model-a"), RequestStatus::Ok, 0.003);
        r1.attempts = 3;
        r1.tool_rounds = 1;
        r1.tokens_in = 30;
        r1.tokens_out = 15;
        r1.cached_tokens_in = 6;
        let a1 = attempt(
            "a1",
            "r1",
            base + 1000,
            AttemptKind::Model,
            Some("local:p1"),
            Some("pm-a"),
            None,
            AttemptStatus::Error,
            0.0,
        );
        let mut a2 = attempt(
            "a2",
            "r1",
            base + 2000,
            AttemptKind::Model,
            Some("local:p2"),
            Some("pm-b"),
            None,
            AttemptStatus::Ok,
            0.003,
        );
        a2.attempt_index = 1;
        let mut a3 = attempt(
            "a3",
            "r1",
            base + 3000,
            AttemptKind::Tool,
            Some("local:p2"),
            None,
            Some("tool_x"),
            AttemptStatus::Ok,
            0.0,
        );
        a3.attempt_index = 2;
        db.insert_request(&r1, &[a1, a2, a3]).unwrap();

        // Request 2: error, null model, next hour, model attempt with timeout.
        let mut r2 = request(
            "r2",
            base + hour + 500,
            None,
            RequestStatus::Error,
            0.001234567,
        );
        r2.kind = RequestKind::McpTool;
        r2.wire_format = WireFormat::Mcp;
        r2.attempts = 1;
        let a4 = attempt(
            "a4",
            "r2",
            base + hour + 500,
            AttemptKind::Model,
            Some("local:p3"),
            Some("pm-c"),
            None,
            AttemptStatus::Timeout,
            0.001234567,
        );
        db.insert_request(&r2, &[a4]).unwrap();

        // Request 3: cancelled, next day (Sunday 2026-12-27), no attempts.
        let mut r3 = request(
            "r3",
            base + 86_400_000 + 3_600_000,
            Some("model-b"),
            RequestStatus::Cancelled,
            0.0,
        );
        r3.attempts = 0;
        r3.tokens_in = 0;
        r3.tokens_out = 0;
        r3.cached_tokens_in = 0;
        db.insert_request(&r3, &[]).unwrap();

        // Request 4: ok on Monday 2026-12-28 (new ISO week), model attempts with media.
        let monday = 1_798_416_000_000i64;
        let mut r4 = request("r4", monday + 5, Some("model-a"), RequestStatus::Ok, 0.002);
        r4.attempts = 1;
        let a5 = attempt(
            "a5",
            "r4",
            monday + 5,
            AttemptKind::Media,
            Some("local:p1"),
            None,
            Some("media_y"),
            AttemptStatus::Ok,
            0.002,
        );
        db.insert_request(&r4, &[a5]).unwrap();
    }

    #[test]
    fn rollups_match_raw_aggregates() {
        let (_dir, db) = open_db();
        seed_mixed(&db);
        let from = 1_798_243_200_000i64;
        let to = 1_798_500_000_000i64;

        // Requests totals match raw requests (same nano rounding).
        let mut i = input(from, to);
        i.source = Some("requests".to_string());
        let report = run(&db, &i);
        let conn = db.lock();
        let (requests, errors, tokens_in, tokens_out, cached, cost_nanos_raw): (
            i64,
            i64,
            i64,
            i64,
            i64,
            i64,
        ) = conn
            .query_row(
                "SELECT COUNT(*), SUM(status != 'ok'), SUM(tokens_in), SUM(tokens_out), \
                 SUM(cached_tokens_in), SUM(CAST(ROUND(cost_usd * 1e9) AS INTEGER)) FROM requests",
                [],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(report.totals.requests, requests);
        assert_eq!(report.totals.errors, errors);
        assert_eq!(report.totals.tokens_in, tokens_in);
        assert_eq!(report.totals.tokens_out, tokens_out);
        assert_eq!(report.totals.cached_tokens_in, cached);
        assert!(
            (report.totals.cost_usd - cost_nanos_raw as f64 / 1e9).abs() < 1e-12,
            "{} vs {}",
            report.totals.cost_usd,
            cost_nanos_raw as f64 / 1e9
        );
        assert_eq!(report.totals.latency_ms_max, Some(100));
        assert_eq!(report.totals.latency_ms_avg, Some(100.0));

        // Full-dimension grouping by hour + all request dims equals raw GROUP BY.
        let mut i = input(from, to);
        i.bucket = Some("hour".to_string());
        i.group_by = Some("model,kind".to_string());
        i.limit = Some(500);
        let report = run(&db, &i);
        let raw: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM (SELECT strftime('%Y-%m-%dT%H:00Z', started_at / 1000, 'unixepoch') AS h, \
                 COALESCE(model, '') AS m, kind AS k FROM requests GROUP BY 1, 2, 3)",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(report.rows.len() as i64, raw);
        assert!(!report.truncated);

        // Requests grouped by model: every cell matches a raw aggregate.
        let mut i = input(from, to);
        i.group_by = Some("model".to_string());
        i.order_by = Some("cost_usd".to_string());
        i.order = Some("desc".to_string());
        let report = run(&db, &i);
        for row in &report.rows {
            let model = row.dims[0].clone().unwrap_or_default();
            let (cnt, err, tin, tout, cached, nanos): (i64, i64, i64, i64, i64, i64) = conn
                .query_row(
                    "SELECT COUNT(*), SUM(status != 'ok'), SUM(tokens_in), SUM(tokens_out), \
                     SUM(cached_tokens_in), SUM(CAST(ROUND(cost_usd * 1e9) AS INTEGER)) \
                     FROM requests WHERE COALESCE(model, '') = ?1",
                    params![model],
                    |r| {
                        Ok((
                            r.get(0)?,
                            r.get(1)?,
                            r.get(2)?,
                            r.get(3)?,
                            r.get(4)?,
                            r.get(5)?,
                        ))
                    },
                )
                .unwrap();
            assert_eq!(row.metrics.requests, cnt, "model {model}");
            assert_eq!(row.metrics.errors, err);
            assert_eq!(row.metrics.tokens_in, tin);
            assert_eq!(row.metrics.tokens_out, tout);
            assert_eq!(row.metrics.cached_tokens_in, cached);
            assert!((row.metrics.cost_usd - nanos as f64 / 1e9).abs() < 1e-12);
        }

        // Attempts rollup: full dimensions (hour + all attempt dims + request_kind) equals
        // raw attempts grouped the same way.
        let mut i = input(from, to);
        i.source = Some("attempts".to_string());
        i.bucket = Some("hour".to_string());
        i.group_by = Some("plugin_id,provider_model".to_string());
        i.limit = Some(500);
        let report = run(&db, &i);
        let attempt_totals = run(&db, &{
            let mut i = input(from, to);
            i.source = Some("attempts".to_string());
            i
        });
        let (raw_attempts, raw_errors, raw_tin, raw_tout, raw_cached, raw_nanos): (
            i64,
            i64,
            i64,
            i64,
            i64,
            i64,
        ) = conn
            .query_row(
                "SELECT COUNT(*), SUM(status != 'ok'), SUM(tokens_in), SUM(tokens_out), \
                 SUM(cached_tokens_in), SUM(CAST(ROUND(cost_usd * 1e9) AS INTEGER)) \
                 FROM request_attempts",
                [],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(attempt_totals.totals.attempts, Some(raw_attempts));
        assert_eq!(attempt_totals.totals.errors, raw_errors);
        assert_eq!(attempt_totals.totals.tokens_in, raw_tin);
        assert_eq!(attempt_totals.totals.tokens_out, raw_tout);
        assert_eq!(attempt_totals.totals.cached_tokens_in, raw_cached);
        assert!((attempt_totals.totals.cost_usd - raw_nanos as f64 / 1e9).abs() < 1e-12);

        // Per-group attempts, tokens, errors and cost equal raw GROUP BY over attempts.
        for row in &report.rows {
            let plugin = row.dims[0].clone().unwrap_or_default();
            let provider_model = row.dims[1].clone().unwrap_or_default();
            let (attempts, errs, tin, cost_nanos): (i64, i64, i64, i64) = conn
                .query_row(
                    "SELECT COUNT(*), SUM(status != 'ok'), SUM(tokens_in), \
                     SUM(CAST(ROUND(cost_usd * 1e9) AS INTEGER)) FROM request_attempts \
                     WHERE COALESCE(plugin_id, '') = ?1 AND COALESCE(provider_model, '') = ?2",
                    params![plugin, provider_model],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .unwrap();
            assert_eq!(row.metrics.attempts, Some(attempts));
            assert_eq!(row.metrics.errors, errs);
            assert_eq!(row.metrics.tokens_in, tin);
            assert!((row.metrics.cost_usd - cost_nanos as f64 / 1e9).abs() < 1e-12);
            // Grouped requests never exceed attempts.
            assert!(row.metrics.requests <= attempts);
        }

        // Every attempt dimension filter/group is accepted.
        for dim in [
            "plugin_id",
            "provider_model",
            "entry",
            "kind",
            "status",
            "error_code",
            "request_kind",
        ] {
            let mut i = input(from, to);
            i.source = Some("attempts".to_string());
            i.group_by = Some(dim.to_string());
            let report = run(&db, &i);
            assert!(report.totals.attempts.unwrap_or(0) > 0, "dim {dim}");
        }

        // Requests constructor re-exported for other tests.
        let _ = RequestKind::Chat;
    }

    #[test]
    fn invariants_hold_across_sources_and_rows() {
        let (_dir, db) = open_db();
        seed_mixed(&db);
        let from = 1_798_243_200_000i64;
        let to = 1_798_500_000_000i64;
        let requests = run(&db, &{
            let mut i = input(from, to);
            i.source = Some("requests".to_string());
            i
        });
        let attempts = run(&db, &{
            let mut i = input(from, to);
            i.source = Some("attempts".to_string());
            i
        });
        assert!(
            (requests.totals.cost_usd - attempts.totals.cost_usd).abs() < 1e-9,
            "request cost {} != attempt cost {}",
            requests.totals.cost_usd,
            attempts.totals.cost_usd
        );
        assert_eq!(requests.totals.tokens_in, attempts.totals.tokens_in);
        assert_eq!(requests.totals.tokens_out, attempts.totals.tokens_out);
        assert_eq!(
            requests.totals.cached_tokens_in,
            attempts.totals.cached_tokens_in
        );

        // Rows sum to totals when not truncated.
        for source in ["requests", "attempts"] {
            for group_by in [None, Some("model"), Some("plugin_id"), Some("status")] {
                if source == "requests" && group_by == Some("plugin_id") {
                    continue;
                }
                if source == "attempts" && group_by == Some("model") {
                    continue;
                }
                let mut i = input(from, to);
                i.source = Some(source.to_string());
                i.group_by = group_by.map(str::to_string);
                let report = run(&db, &i);
                assert!(!report.truncated);
                let sum_requests: i64 = report.rows.iter().map(|r| r.metrics.requests).sum();
                let sum_errors: i64 = report.rows.iter().map(|r| r.metrics.errors).sum();
                let sum_tin: i64 = report.rows.iter().map(|r| r.metrics.tokens_in).sum();
                let sum_cost: f64 = report.rows.iter().map(|r| r.metrics.cost_usd).sum();
                assert_eq!(
                    sum_requests,
                    report.totals.requests,
                    "{source} {}",
                    group_by.unwrap_or("none")
                );
                assert_eq!(sum_errors, report.totals.errors);
                assert_eq!(sum_tin, report.totals.tokens_in);
                assert!((sum_cost - report.totals.cost_usd).abs() < 1e-9);
                if source == "attempts" {
                    let sum_attempts: i64 = report
                        .rows
                        .iter()
                        .map(|r| r.metrics.attempts.unwrap_or(0))
                        .sum();
                    assert_eq!(sum_attempts, report.totals.attempts.unwrap_or(0));
                    assert!(report.totals.requests <= report.totals.attempts.unwrap_or(0));
                }
            }
        }
    }

    #[test]
    fn buckets_are_utc_half_open_and_week_starts_monday() {
        let (_dir, db) = open_db();
        // Sunday 2026-12-20 23:59:59.999, Monday 2026-12-21 00:00, Sunday 2026-12-27
        // 23:59:59.999, Monday 2026-12-28 00:00, and 2026-12-31 / 2027-01-01 month edge.
        let cases = [
            ("d0", 1_797_811_199_999i64), // 2026-12-20T23:59:59.999Z (Sunday)
            ("d1", 1_797_811_200_000i64), // 2026-12-21T00:00:00Z (Monday)
            ("d2", 1_798_415_999_999i64), // 2026-12-27T23:59:59.999Z (Sunday)
            ("d3", 1_798_416_000_000i64), // 2026-12-28T00:00:00Z (Monday)
            ("d4", 1_798_675_200_000i64), // 2026-12-31T00:00:00Z
            ("d5", 1_798_761_600_000i64), // 2027-01-01T00:00:00Z
        ];
        for (id, ts) in cases {
            let request = request(id, ts, Some("m"), RequestStatus::Ok, 0.001);
            db.insert_request(&request, &[]).unwrap();
        }
        let from = cases[0].1 - 1000;
        let to = cases[5].1 + 1000;

        let mut i = input(from, to);
        i.bucket = Some("day".to_string());
        i.order_by = Some("bucket_start".to_string());
        i.order = Some("asc".to_string());
        let report = run(&db, &i);
        let buckets: Vec<(Option<String>, i64)> = report
            .rows
            .iter()
            .map(|r| (r.bucket_start.clone(), r.metrics.requests))
            .collect();
        assert_eq!(
            buckets,
            vec![
                (Some("2026-12-20T00:00:00.000Z".to_string()), 1),
                (Some("2026-12-21T00:00:00.000Z".to_string()), 1),
                (Some("2026-12-27T00:00:00.000Z".to_string()), 1),
                (Some("2026-12-28T00:00:00.000Z".to_string()), 1),
                (Some("2026-12-31T00:00:00.000Z".to_string()), 1),
                (Some("2027-01-01T00:00:00.000Z".to_string()), 1),
            ]
        );

        let mut i = input(from, to);
        i.bucket = Some("week".to_string());
        i.order_by = Some("bucket_start".to_string());
        i.order = Some("asc".to_string());
        let report = run(&db, &i);
        let weeks: Vec<(Option<String>, i64)> = report
            .rows
            .iter()
            .map(|r| (r.bucket_start.clone(), r.metrics.requests))
            .collect();
        assert_eq!(
            weeks,
            vec![
                (Some("2026-12-14T00:00:00.000Z".to_string()), 1),
                (Some("2026-12-21T00:00:00.000Z".to_string()), 2),
                (Some("2026-12-28T00:00:00.000Z".to_string()), 3),
            ]
        );

        let mut i = input(from, to);
        i.bucket = Some("month".to_string());
        i.order_by = Some("bucket_start".to_string());
        i.order = Some("asc".to_string());
        let report = run(&db, &i);
        let months: Vec<(Option<String>, i64)> = report
            .rows
            .iter()
            .map(|r| (r.bucket_start.clone(), r.metrics.requests))
            .collect();
        // 2026-12-31 week bucket is 2026-12-28, but month bucket is December 2026.
        assert_eq!(
            months,
            vec![
                (Some("2026-12-01T00:00:00.000Z".to_string()), 5),
                (Some("2027-01-01T00:00:00.000Z".to_string()), 1),
            ]
        );

        let mut i = input(from, to);
        i.bucket = Some("hour".to_string());
        i.order_by = Some("bucket_start".to_string());
        i.order = Some("asc".to_string());
        let report = run(&db, &i);
        assert_eq!(
            report.rows[0].bucket_start.as_deref(),
            Some("2026-12-20T23:00:00.000Z")
        );
        assert_eq!(
            report.rows.last().unwrap().bucket_start.as_deref(),
            Some("2027-01-01T00:00:00.000Z")
        );

        // Half-open bounds: a request at exactly `to` is excluded.
        let exact = 1_798_416_000_000i64;
        let report = run(&db, &{
            let i = input(exact, cases[5].1 + 1000);
            i
        });
        assert_eq!(report.totals.requests, 3); // d3, d4, d5
        let report = run(&db, &{
            let i = input(exact, exact);
            i
        });
        assert_eq!(report.totals.requests, 0);
        assert_eq!(report.totals.latency_ms_avg, None);
        assert_eq!(report.totals.latency_ms_max, None);
        assert_eq!(report.totals.cost_usd, 0.0);
        assert!(!report.truncated);
        // L8 (review-user): no group_by/bucket and zero requests → rows: [] (totals keep zeros).
        assert!(report.rows.is_empty());
        assert_eq!(report.totals.requests, 0);
        assert_eq!(report.totals.cost_usd, 0.0);
    }

    // --- ordering, limits, filters, truncation --------------------------------

    #[test]
    fn order_limit_filter_and_truncation() {
        let (_dir, db) = open_db();
        let base = 1_798_243_200_000i64;
        for (index, (model, cost, status)) in [
            ("a", 0.003, RequestStatus::Ok),
            ("b", 0.002, RequestStatus::Error),
            ("c", 0.001, RequestStatus::Ok),
        ]
        .into_iter()
        .enumerate()
        {
            let mut r = request(
                &format!("r{index}"),
                base + index as i64 * 1000,
                Some(model),
                status,
                cost,
            );
            r.tokens_in = (index as i64 + 1) * 10;
            r.latency_ms = (index as i64 + 1) * 100;
            db.insert_request(&r, &[]).unwrap();
        }
        let from = base - 1000;
        let to = base + 86_400_000;

        // Default order without bucket: cost_usd desc.
        let mut i = input(from, to);
        i.group_by = Some("model".to_string());
        let report = run(&db, &i);
        let models: Vec<String> = report
            .rows
            .iter()
            .map(|r| r.dims[0].clone().unwrap())
            .collect();
        assert_eq!(models, vec!["a", "b", "c"]);

        for (key, expect_asc, expect_desc) in [
            ("requests", "abc", "abc"),
            ("errors", "acb", "bac"),
            ("error_rate", "acb", "bac"),
            ("tokens_in", "abc", "cba"),
            ("tokens_out", "abc", "abc"),
            ("cached_tokens_in", "abc", "abc"),
            ("cost_usd", "cba", "abc"),
            ("latency_ms_avg", "abc", "cba"),
            ("latency_ms_max", "abc", "cba"),
        ] {
            let mut i = input(from, to);
            i.group_by = Some("model".to_string());
            i.order_by = Some(key.to_string());
            i.order = Some("asc".to_string());
            let asc = run(&db, &i);
            let asc_models: String = asc
                .rows
                .iter()
                .map(|r| r.dims[0].clone().unwrap())
                .collect();
            i.order = Some("desc".to_string());
            let desc = run(&db, &i);
            let desc_models: String = desc
                .rows
                .iter()
                .map(|r| r.dims[0].clone().unwrap())
                .collect();
            assert_eq!(asc_models, expect_asc, "asc {key}");
            assert_eq!(desc_models, expect_desc, "desc {key}");
        }

        // limit + truncated + totals independent of limit/order.
        let mut i = input(from, to);
        i.group_by = Some("model".to_string());
        i.limit = Some(2);
        let limited = run(&db, &i);
        assert_eq!(limited.rows.len(), 2);
        assert!(limited.truncated);
        assert_eq!(limited.totals.requests, 3);
        assert_eq!(limited.totals.cost_usd, 0.006);
        i.limit = Some(3);
        let full = run(&db, &i);
        assert_eq!(full.rows.len(), 3);
        assert!(!full.truncated);
        i.limit = Some(100);
        i.order_by = Some("tokens_in".to_string());
        i.order = Some("asc".to_string());
        let reordered = run(&db, &i);
        assert_eq!(reordered.totals, full.totals);

        // Filters: OR within a field, AND across fields.
        let mut i = input(from, to);
        i.group_by = Some("model".to_string());
        i.model = Some("a,c".to_string());
        let report = run(&db, &i);
        assert_eq!(report.totals.requests, 2);
        assert_eq!(report.rows.len(), 2);
        i.status = Some("ok".to_string());
        i.model = Some("a,b,c".to_string());
        let report = run(&db, &i);
        assert_eq!(report.totals.requests, 2); // b is error, filtered out
        let models: Vec<String> = report
            .rows
            .iter()
            .map(|r| r.dims[0].clone().unwrap())
            .collect();
        assert_eq!(models, vec!["a", "c"]);

        // Null model round-trips as null dim and filters as empty string.
        let null_request = request("rn", base + 5000, None, RequestStatus::Ok, 0.0);
        db.insert_request(&null_request, &[]).unwrap();
        let mut i = input(from, to);
        i.group_by = Some("model".to_string());
        let report = run(&db, &i);
        assert!(report.rows.iter().any(|r| r.dims[0].is_none()));
        i.model = Some("a".to_string());
        let report = run(&db, &i);
        assert_eq!(report.totals.requests, 1);
    }

    // --- percentiles ----------------------------------------------------------

    fn nearest_rank_reference(values: &[i64], percentile: f64) -> Option<f64> {
        if values.is_empty() {
            return None;
        }
        let mut sorted = values.to_vec();
        sorted.sort_unstable();
        let n = sorted.len();
        let rank = ((percentile / 100.0) * n as f64).ceil() as usize;
        let ordinal = rank.clamp(1, n) - 1;
        Some(sorted[ordinal] as f64)
    }

    #[test]
    fn percentiles_match_rust_reference_and_only_apply_to_ok_requests() {
        let (_dir, db) = open_db();
        let base = 1_798_243_200_000i64;
        let mut latencies = Vec::new();
        for index in 1..=100i64 {
            let mut r = request(
                &format!("ok-{index}"),
                base + index * 1000,
                Some(if index % 2 == 0 { "even" } else { "odd" }),
                RequestStatus::Ok,
                0.001,
            );
            r.latency_ms = index * 10;
            latencies.push(r.latency_ms);
            db.insert_request(&r, &[]).unwrap();
        }
        // An error request with extreme latency must not affect percentiles.
        let mut error = request(
            "err",
            base + 200_000,
            Some("even"),
            RequestStatus::Error,
            0.0,
        );
        error.latency_ms = 999_999;
        db.insert_request(&error, &[]).unwrap();

        let mut i = input(base, base + 86_400_000);
        i.percentiles = Some("p50,p95,p99".to_string());
        let report = run(&db, &i);
        assert_eq!(
            report.totals.percentiles.get(&50),
            Some(&nearest_rank_reference(&latencies, 50.0))
        );
        assert_eq!(
            report.totals.percentiles.get(&95),
            Some(&nearest_rank_reference(&latencies, 95.0))
        );
        assert_eq!(
            report.totals.percentiles.get(&99),
            Some(&nearest_rank_reference(&latencies, 99.0))
        );
        assert_eq!(report.totals.percentiles[&50], Some(500.0));
        assert_eq!(report.totals.percentiles[&95], Some(950.0));
        assert_eq!(report.totals.percentiles[&99], Some(990.0));
        // Rollup latency stats still include the error request.
        assert_eq!(report.totals.requests, 101);
        assert_eq!(report.totals.latency_ms_max, Some(999_999));

        // Grouped + bucketed percentiles match the per-group reference.
        let mut i = input(base, base + 86_400_000);
        i.bucket = Some("day".to_string());
        i.group_by = Some("model".to_string());
        i.percentiles = Some("p50,p95".to_string());
        let report = run(&db, &i);
        for row in &report.rows {
            let model = row.dims[0].clone().unwrap();
            let values: Vec<i64> = latencies
                .iter()
                .enumerate()
                .filter(|(index, _)| {
                    let even = index % 2 == 1; // index 0 -> 1 odd
                    (model == "even") == even
                })
                .map(|(_, latency)| *latency)
                .collect();
            assert_eq!(
                row.metrics.percentiles[&50],
                nearest_rank_reference(&values, 50.0)
            );
            assert_eq!(
                row.metrics.percentiles[&95],
                nearest_rank_reference(&values, 95.0)
            );
        }

        // Percentiles absent unless requested.
        let plain = run(&db, &input(base, base + 86_400_000));
        assert!(plain.totals.percentiles.is_empty());

        // Rows without raw rows (older than raw retention) get null percentiles.
        let old_ts = base - 40 * DAY_MS;
        let old = request("old", old_ts, Some("old"), RequestStatus::Ok, 0.001);
        db.insert_request(&old, &[]).unwrap();
        assert_eq!(db.prune_records_before(old_ts + 1).unwrap(), 1);
        let mut i = input(base - 41 * DAY_MS, base + 86_400_000);
        i.group_by = Some("model".to_string());
        i.percentiles = Some("p50".to_string());
        i.limit = Some(500);
        let report = run(&db, &i);
        let old_row = report
            .rows
            .iter()
            .find(|r| r.dims[0].as_deref() == Some("old"))
            .unwrap();
        assert_eq!(old_row.metrics.percentiles[&50], None);
    }

    // --- migration backfill ---------------------------------------------------

    #[test]
    fn migration_0005_backfills_existing_rows() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("router.sqlite3");
        {
            let conn = Connection::open(&path).expect("raw open");
            for sql in [
                include_str!("../migrations/0001_init.sql"),
                include_str!("../migrations/0002_prompt_breakdown.sql"),
                include_str!("../migrations/0003_media_output.sql"),
                include_str!("../migrations/0004_dynamic_catalogs_dependencies.sql"),
            ] {
                conn.execute_batch(sql).expect("apply old migration");
            }
            conn.pragma_update(None, "user_version", 4).unwrap();
            let base = 1_798_243_200_000i64;
            conn.execute(
                "INSERT INTO requests (id, started_at, finished_at, kind, wire_format, model, status, \
                 http_status, latency_ms, tokens_in, tokens_out, cached_tokens_in, cost_usd, \
                 error_code, attempts, tool_rounds) VALUES ('old-r1', ?1, ?2, 'chat', 'openai_chat', \
                 'm1', 'ok', 200, 120, 10, 5, 2, 0.001234567, NULL, 2, 1)",
                params![base, base + 120],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO requests (id, started_at, finished_at, kind, wire_format, model, status, \
                 http_status, latency_ms, tokens_in, tokens_out, cached_tokens_in, cost_usd, \
                 error_code, attempts, tool_rounds) VALUES ('old-r2', ?1, ?2, 'mcp_tool', 'mcp', NULL, \
                 'error', 500, 80, 0, 0, 0, 0.5, 'upstream_error', 1, 0)",
                params![base + 3_600_000, base + 3_600_080],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO request_attempts (id, request_id, attempt_index, kind, plugin_id, \
                 provider_model, entry, status, latency_ms, tokens_in, tokens_out, cached_tokens_in, \
                 cost_usd, error_code, started_at) VALUES ('old-a1', 'old-r1', 0, 'model', 'local:p1', \
                 'pm1', NULL, 'ok', 100, 10, 5, 2, 0.001234567, NULL, ?1)",
                params![base + 10],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO request_attempts (id, request_id, attempt_index, kind, plugin_id, \
                 provider_model, entry, status, latency_ms, tokens_in, tokens_out, cached_tokens_in, \
                 cost_usd, error_code, started_at) VALUES ('old-a2', 'old-r1', 1, 'tool', 'local:p1', \
                 NULL, 'tool_x', 'ok', 20, 0, 0, 0, 0.0, NULL, ?1)",
                params![base + 20],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO request_attempts (id, request_id, attempt_index, kind, plugin_id, \
                 provider_model, entry, status, latency_ms, tokens_in, tokens_out, cached_tokens_in, \
                 cost_usd, error_code, started_at) VALUES ('old-a3', 'old-r2', 0, 'model', 'local:p2', \
                 'pm2', NULL, 'timeout', 80, 0, 0, 0, 0.5, 'upstream_error', ?1)",
                params![base + 3_600_010],
            )
            .unwrap();
        }

        let db = Db::open(&path).expect("open migrated");
        // 0005 analytics + 0006 timeout_ms + 0007 registries + 0008 plugin_updates
        // + 0009 oauth + 0010 descriptor_snapshot + 0011 fts_meta
        // + 0012 plugin_source_tags asset (D248, D251, D261, D265, D271, D268, D298, D344).
        assert_eq!(db.user_version().unwrap(), 12);
        let base = 1_798_243_200_000i64;

        let requests = run(&db, &{
            let mut i = input(base, base + 2 * 3_600_000);
            i.source = Some("requests".to_string());
            i
        });
        assert_eq!(requests.totals.requests, 2);
        assert_eq!(requests.totals.errors, 1);
        assert_eq!(requests.totals.tokens_in, 10);
        assert_eq!(
            requests.totals.cost_usd,
            (1_234_567i64 + 500_000_000i64) as f64 / 1e9
        );
        assert_eq!(requests.totals.latency_ms_max, Some(120));

        let attempts = run(&db, &{
            let mut i = input(base, base + 2 * 3_600_000);
            i.source = Some("attempts".to_string());
            i
        });
        assert_eq!(attempts.totals.attempts, Some(3));
        // Per-request de-duplicated per (hour, dims): old-r1 has a model and a tool
        // attempt group, old-r2 one model group → 3.
        assert_eq!(attempts.totals.requests, 3);
        assert_eq!(attempts.totals.errors, 1);
        assert_eq!(
            attempts.totals.cost_usd,
            (1_234_567i64 + 500_000_000i64) as f64 / 1e9
        );
        let by_entry = run(&db, &{
            let mut i = input(base, base + 2 * 3_600_000);
            i.source = Some("attempts".to_string());
            i.group_by = Some("entry".to_string());
            i
        });
        assert_eq!(by_entry.rows.len(), 2); // '' (model attempts) and tool_x
        let tool = by_entry
            .rows
            .iter()
            .find(|r| r.dims[0].as_deref() == Some("tool_x"))
            .unwrap();
        assert_eq!(tool.metrics.attempts, Some(1));
        assert_eq!(tool.metrics.requests, 1);

        // The covering indexes replaced requests_model.
        let conn = db.lock();
        let exists: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'requests_model'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(exists, 0);
        for index in [
            "requests_analytics_model",
            "request_attempts_analytics_provider",
        ] {
            let found: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?1",
                    params![index],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(found, 1, "missing index {index}");
        }
    }

    // --- retention prune ------------------------------------------------------

    #[test]
    fn raw_prune_keeps_rollups_and_rollup_prune_has_its_own_cutoff() {
        let (_dir, db) = open_db();
        let old = 1_798_243_200_000i64; // 2026-12-26
        let r = request("old", old, Some("m"), RequestStatus::Ok, 0.001);
        db.insert_request(&r, &[]).unwrap();
        let recent = old + 10 * DAY_MS;
        let r2 = request("recent", recent, Some("m"), RequestStatus::Ok, 0.002);
        db.insert_request(&r2, &[]).unwrap();

        // Raw prune removes the old request (rollups untouched).
        assert_eq!(db.prune_records_before(old + 1).unwrap(), 1);
        assert!(db.get_record("old").unwrap().is_none());
        let report = run(&db, &{
            let i = input(old - 1000, old + 1000);
            i
        });
        assert_eq!(report.totals.requests, 1);
        assert_eq!(report.totals.cost_usd, 0.001);

        // Rollup prune before the recent hour removes only the old hour.
        let cutoff_hour = hour_key(recent);
        let removed = db.prune_rollups_before(&cutoff_hour).unwrap();
        assert_eq!(removed, 1);
        let report_old = run(&db, &{
            let i = input(old - 1000, old + 1000);
            i
        });
        assert_eq!(report_old.totals.requests, 0);
        let report_recent = run(&db, &{
            let i = input(recent - 1000, recent + 1000);
            i
        });
        assert_eq!(report_recent.totals.requests, 1);
    }

    // --- concurrency and deadline --------------------------------------------

    #[test]
    fn reader_is_read_only_and_does_not_block_the_writer() {
        let (_dir, db) = open_db();
        let db = Arc::new(db);
        let base = 1_798_243_200_000i64;
        for index in 0..200i64 {
            let r = request(
                &format!("seed-{index}"),
                base + index * 1000,
                Some("m"),
                RequestStatus::Ok,
                0.001,
            );
            db.insert_request(&r, &[]).unwrap();
        }
        // Reader is query_only.
        {
            let reader = db.reader();
            let write = reader.execute(
                "INSERT INTO analytics_requests_hourly (hour, model, kind, wire_format, status, \
                 error_code, requests, errors, tokens_in, tokens_out, cached_tokens_in, cost_nanos, \
                 latency_ms_sum, latency_ms_max, attempts_sum, tool_rounds_sum) VALUES \
                 ('2026-01-01T00:00Z', '', 'chat', 'mcp', 'ok', '', 1, 0, 0, 0, 0, 0, 0, 0, 0, 0)",
                [],
            );
            assert!(write.is_err(), "reader connection must be read-only");
        }

        let query = AnalyticsQuery::parse(
            &{
                let mut i = input(base, base + 86_400_000);
                i.group_by = Some("model".to_string());
                i
            },
            base,
        )
        .unwrap();
        let reader_db = Arc::clone(&db);
        let worker = std::thread::spawn(move || reader_db.analytics_query(&query));
        // Meanwhile the writer inserts and commits on the writer connection.
        for index in 200..260i64 {
            let r = request(
                &format!("live-{index}"),
                base + index * 1000,
                Some("live"),
                RequestStatus::Ok,
                0.001,
            );
            db.insert_request(&r, &[])
                .expect("writer commit during reader query");
        }
        let report = worker.join().expect("join").expect("reader query");
        assert!(report.totals.requests >= 200);
        // The live rows are visible after the read snapshot.
        let after = run(&db, &{
            let mut i = input(base, base + 86_400_000);
            i.group_by = Some("model".to_string());
            i
        });
        assert_eq!(after.totals.requests, 260);
    }

    #[test]
    fn analytics_deadline_interrupts_and_returns_timeout() {
        let (_dir, db) = open_db();
        let base = 1_798_243_200_000i64;
        for index in 0..2_000i64 {
            let mut r = request(
                &format!("r-{index}"),
                base + index * 1000,
                Some("m"),
                RequestStatus::Ok,
                0.001,
            );
            r.latency_ms = index;
            db.insert_request(&r, &[]).unwrap();
        }
        let query = AnalyticsQuery::parse(
            &{
                let mut i = input(base, base + 86_400_000);
                i.percentiles = Some("p50,p95,p99".to_string());
                i
            },
            base,
        )
        .unwrap();
        // Zero deadline interrupts the first query at the progress handler.
        let error = db.analytics_query_with_deadline(&query, 0).unwrap_err();
        assert!(matches!(error, AnalyticsError::Timeout), "{error:?}");
        // A generous deadline succeeds, and the handler is cleared afterwards.
        let report = db
            .analytics_query_with_deadline(&query, 60_000)
            .expect("query with deadline");
        assert_eq!(report.totals.requests, 2_000);
        assert_eq!(report.totals.percentiles[&50], Some(999.0));
    }

    #[test]
    fn reader_acquisition_is_bounded_by_query_deadline() {
        use std::sync::Arc;
        let (_dir, db) = open_db();
        let db = Arc::new(db);
        let base = 1_798_243_200_000i64;
        let mut input = input(base, base + 86_400_000);
        input.percentiles = Some("p50".to_string());
        let query = AnalyticsQuery::parse(&input, base + 86_400_000).expect("query");
        let held = db.reader_mutex().lock().unwrap();
        let db_waiter = Arc::clone(&db);
        let query_waiter = query.clone();
        let handle = std::thread::spawn(move || {
            let started = std::time::Instant::now();
            let result = db_waiter.analytics_query_with_deadline(&query_waiter, 30);
            (result, started.elapsed())
        });
        let (result, elapsed) = handle.join().unwrap();
        assert!(matches!(result, Err(AnalyticsError::Timeout)), "{result:?}");
        assert!(
            elapsed < std::time::Duration::from_millis(200),
            "waited {elapsed:?} bound to the 30 ms deadline"
        );
        drop(held);
        // Once the reader is free the same query succeeds.
        let report = db
            .analytics_query_with_deadline(&query, 5_000)
            .expect("query after release");
        assert_eq!(report.totals.requests, 0);
    }
}
