//! Usage analytics admin op (`GET /api/v1/admin/analytics`, MCP
//! `admin_analytics_query`, D251): structured query args → rollup query on the read-only
//! reader connection, JSON response or RFC 4180 CSV export.

use atomic_router_control_macros::{admin_args, admin_op};
use atomic_router_shared::error::{ErrorKind, RouterError};
use atomic_router_store::analytics::{
    AnalyticsError, AnalyticsInput, AnalyticsMetrics, AnalyticsQuery, AnalyticsReport,
    AnalyticsRow, AnalyticsSource, format_iso_ms, parse_timestamp_ms,
};
use axum::extract::{Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde::de::{self, Deserializer, SeqAccess, Visitor};
use serde_json::{Map, Value, json};
use std::sync::Arc;

use crate::Control;

fn invalid_field(field: &str, message: impl Into<String>) -> RouterError {
    RouterError::new(ErrorKind::InvalidRequest, message).with_field(field)
}

/// Accepts a comma-separated string OR a JSON array of strings for list-like MCP args
/// (L5: agents send `["model"]`, curl sends `group_by=model`); null/absent → None.
fn string_or_list<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    struct StringOrList;
    impl<'de> Visitor<'de> for StringOrList {
        type Value = Option<String>;
        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("a string or an array of strings")
        }
        fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_some<D2: Deserializer<'de>>(
            self,
            deserializer: D2,
        ) -> Result<Self::Value, D2::Error> {
            deserializer.deserialize_any(self)
        }
        fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
            Ok(Some(value.to_string()))
        }
        fn visit_string<E: de::Error>(self, value: String) -> Result<Self::Value, E> {
            Ok(Some(value))
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut items: Vec<String> = Vec::new();
            while let Some(value) = seq.next_element::<Option<String>>()? {
                if let Some(value) = value {
                    items.push(value);
                }
            }
            Ok(Some(items.join(",")))
        }
    }
    deserializer.deserialize_any(StringOrList)
}

fn analytics_error(error: AnalyticsError) -> RouterError {
    match error {
        AnalyticsError::Invalid { field, message } => {
            RouterError::new(ErrorKind::InvalidRequest, message).with_field(&field)
        }
        AnalyticsError::Timeout => RouterError::new(
            ErrorKind::Timeout,
            format!(
                "analytics query exceeded the {} ms deadline",
                atomic_router_store::analytics::ANALYTICS_QUERY_TIMEOUT_MS
            ),
        )
        .with_details(json!({ "deadline": "analytics_query_ms" })),
        AnalyticsError::Store(error) => {
            RouterError::new(ErrorKind::Internal, format!("store: {error}"))
        }
    }
}

/// Query arguments for `admin_analytics_query` (REST query params = MCP JSON args, D251).
#[admin_args]
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct AnalyticsArgs {
    /// Which fact view to read: `requests` (default) or `attempts`.
    #[arg(query)]
    #[schemars(extend("enum" = ["requests", "attempts"]))]
    pub source: Option<String>,
    /// Shorthand for `from` when `from` is absent: `24h`, `7d`, `30d` (default), `90d` or `all`.
    #[arg(query)]
    #[schemars(extend("enum" = ["24h", "7d", "30d", "90d", "all"]))]
    pub range: Option<String>,
    /// Range start, inclusive: RFC 3339 UTC or unix milliseconds.
    #[arg(query)]
    pub from: Option<String>,
    /// Range end, exclusive: RFC 3339 UTC or unix milliseconds (default now).
    #[arg(query)]
    pub to: Option<String>,
    /// Time bucket: `none` (default), `hour`, `day`, `week` (Monday start) or `month`.
    #[arg(query)]
    #[schemars(extend("enum" = ["none", "hour", "day", "week", "month"]))]
    pub bucket: Option<String>,
    /// Comma-separated dimensions (0–2). requests: model,kind,status,wire_format,error_code;
    /// attempts: plugin_id,provider_model,entry,kind,status,error_code,request_kind.
    #[arg(query)]
    #[serde(default, deserialize_with = "string_or_list")]
    pub group_by: Option<String>,
    /// Order key: bucket_start, requests, errors, error_rate, tokens_in, tokens_out,
    /// cached_tokens_in, cost_usd, latency_ms_avg or latency_ms_max.
    #[arg(query)]
    #[schemars(extend("enum" = [
        "bucket_start", "requests", "errors", "error_rate", "tokens_in", "tokens_out",
        "cached_tokens_in", "cost_usd", "latency_ms_avg", "latency_ms_max"
    ]))]
    pub order_by: Option<String>,
    /// Sort direction: `asc` or `desc`.
    #[arg(query)]
    #[schemars(extend("enum" = ["asc", "desc"]))]
    pub order: Option<String>,
    /// Maximum rows, 1..=500 (default 100).
    #[arg(query)]
    #[schemars(range(min = 1, max = 500))]
    pub limit: Option<i64>,
    /// Comma list from `p50,p95,p99`; opt-in raw percentiles (source=requests only).
    #[arg(query)]
    #[serde(default, deserialize_with = "string_or_list")]
    pub percentiles: Option<String>,
    /// Requests source: comma-separated exact `requests.model` values.
    #[arg(query)]
    #[serde(default, deserialize_with = "string_or_list")]
    pub model: Option<String>,
    /// Comma list: `requests.kind` for source=requests, attempt kind (model|tool|media) for attempts.
    #[arg(query)]
    #[serde(default, deserialize_with = "string_or_list")]
    pub kind: Option<String>,
    /// Attempts source only: owning `requests.kind` filter.
    #[arg(query)]
    #[serde(default, deserialize_with = "string_or_list")]
    pub request_kind: Option<String>,
    /// Comma list: ok, error, cancelled (attempts also timeout).
    #[arg(query)]
    #[serde(default, deserialize_with = "string_or_list")]
    pub status: Option<String>,
    /// Requests source only: wire format filter.
    #[arg(query)]
    #[serde(default, deserialize_with = "string_or_list")]
    pub wire_format: Option<String>,
    /// Comma list of exact error codes.
    #[arg(query)]
    #[serde(default, deserialize_with = "string_or_list")]
    pub error_code: Option<String>,
    /// Attempts source: provider plugin id (alias `provider` also accepted).
    #[arg(query)]
    #[serde(default, deserialize_with = "string_or_list")]
    pub plugin_id: Option<String>,
    /// Alias of `plugin_id` (attempts source).
    #[arg(query)]
    #[serde(default, deserialize_with = "string_or_list")]
    pub provider: Option<String>,
    /// Attempts source: resolved provider model.
    #[arg(query)]
    #[serde(default, deserialize_with = "string_or_list")]
    pub provider_model: Option<String>,
    /// Attempts source: tool/media entry name.
    #[arg(query)]
    #[serde(default, deserialize_with = "string_or_list")]
    pub entry: Option<String>,
    /// REST response format: `json` or `csv` (MCP always returns JSON).
    #[arg(query)]
    #[schemars(extend("enum" = ["json", "csv"]))]
    pub format: Option<String>,
}

impl From<&AnalyticsArgs> for AnalyticsInput {
    fn from(args: &AnalyticsArgs) -> Self {
        AnalyticsInput {
            source: args.source.clone(),
            range: args.range.clone(),
            from: args.from.clone(),
            to: args.to.clone(),
            bucket: args.bucket.clone(),
            group_by: args.group_by.clone(),
            order_by: args.order_by.clone(),
            order: args.order.clone(),
            limit: args.limit,
            percentiles: args.percentiles.clone(),
            model: args.model.clone(),
            kind: args.kind.clone(),
            request_kind: args.request_kind.clone(),
            status: args.status.clone(),
            wire_format: args.wire_format.clone(),
            error_code: args.error_code.clone(),
            plugin_id: args.plugin_id.clone(),
            provider: args.provider.clone(),
            provider_model: args.provider_model.clone(),
            entry: args.entry.clone(),
        }
    }
}

fn validate_format(args: &AnalyticsArgs) -> Result<(), RouterError> {
    if let Some(format) = args.format.as_deref()
        && !matches!(format, "json" | "csv")
    {
        return Err(invalid_field(
            "format",
            format!("`format` must be json or csv, got {format:?}"),
        ));
    }
    Ok(())
}

fn metrics_json(metrics: &AnalyticsMetrics, source: AnalyticsSource, percentiles: &[u8]) -> Value {
    let mut map = Map::new();
    map.insert("requests".to_string(), json!(metrics.requests));
    if source == AnalyticsSource::Attempts {
        map.insert("attempts".to_string(), json!(metrics.attempts.unwrap_or(0)));
    }
    map.insert("errors".to_string(), json!(metrics.errors));
    map.insert("error_rate".to_string(), json!(metrics.error_rate));
    map.insert("tokens_in".to_string(), json!(metrics.tokens_in));
    map.insert("tokens_out".to_string(), json!(metrics.tokens_out));
    map.insert(
        "cached_tokens_in".to_string(),
        json!(metrics.cached_tokens_in),
    );
    map.insert("cost_usd".to_string(), json!(metrics.cost_usd));
    map.insert("latency_ms_avg".to_string(), json!(metrics.latency_ms_avg));
    map.insert("latency_ms_max".to_string(), json!(metrics.latency_ms_max));
    for p in percentiles {
        map.insert(
            format!("latency_ms_p{p}"),
            json!(metrics.percentiles.get(p).copied().flatten()),
        );
    }
    Value::Object(map)
}

fn row_json(row: &AnalyticsRow, report: &AnalyticsReport) -> Value {
    let mut map = Map::new();
    if report.bucket != atomic_router_store::analytics::AnalyticsBucket::None {
        map.insert("bucket_start".to_string(), json!(row.bucket_start));
    }
    for (index, dim) in report.group_by.iter().enumerate() {
        map.insert(
            dim.clone(),
            json!(row.dims.get(index).and_then(|value| value.clone())),
        );
    }
    if let Value::Object(metrics) = metrics_json(&row.metrics, report.source, &report.percentiles) {
        for (key, value) in metrics {
            map.insert(key, value);
        }
    }
    Value::Object(map)
}

fn report_json(report: &AnalyticsReport) -> Value {
    json!({
        "source": report.source.as_str(),
        "from": format_iso_ms(report.from_ms),
        "to": format_iso_ms(report.to_ms),
        "from_ms": report.from_ms,
        "to_ms": report.to_ms,
        "bucket": report.bucket.as_str(),
        "group_by": report.group_by,
        "currency": "USD",
        "totals": metrics_json(&report.totals, report.source, &report.percentiles),
        "rows": report
            .rows
            .iter()
            .map(|row| row_json(row, report))
            .collect::<Vec<_>>(),
        "row_count": report.rows.len(),
        "truncated": report.truncated,
        "generated_at": format_iso_ms(report.generated_at_ms),
    })
}

/// RFC 4180 field escaping plus a leading apostrophe for spreadsheet formula sigils
/// (`=`, `+`, `-`, `@`), also when preceded by leading whitespace/tab/CR (L7), plus
/// fields starting with tab or CR themselves.
fn csv_escape(value: &str) -> String {
    let trimmed = value.trim_start_matches([' ', '\t', '\r', '\n']);
    let guarded = if trimmed.starts_with(['=', '+', '-', '@', '\t', '\r'])
        || value.starts_with(['\t', '\r'])
    {
        format!("'{value}")
    } else {
        value.to_string()
    };
    if guarded.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", guarded.replace('"', "\"\""))
    } else {
        guarded
    }
}

/// CSV export cap for the analytics endpoint (D251).
const ANALYTICS_CSV_MAX_ROWS: i64 = 50_000;

fn csv_header(report: &AnalyticsReport) -> String {
    let mut columns: Vec<String> = vec!["bucket_start".to_string()];
    columns.extend(report.group_by.iter().cloned());
    columns.push("requests".to_string());
    columns.push("errors".to_string());
    columns.push("error_rate".to_string());
    if report.source == AnalyticsSource::Attempts {
        columns.push("attempts".to_string());
    }
    columns.extend(
        [
            "tokens_in",
            "tokens_out",
            "cached_tokens_in",
            "cost_usd",
            "latency_ms_avg",
            "latency_ms_max",
        ]
        .map(str::to_string),
    );
    columns.join(",")
}

fn csv_row(row: &AnalyticsRow, report: &AnalyticsReport) -> String {
    let mut cells: Vec<String> = Vec::new();
    cells.push(
        row.bucket_start
            .as_deref()
            .map(csv_escape)
            .unwrap_or_default(),
    );
    for index in 0..report.group_by.len() {
        cells.push(
            row.dims
                .get(index)
                .and_then(|value| value.as_deref())
                .map(csv_escape)
                .unwrap_or_default(),
        );
    }
    let metrics = &row.metrics;
    cells.push(metrics.requests.to_string());
    cells.push(metrics.errors.to_string());
    cells.push(metrics.error_rate.to_string());
    if report.source == AnalyticsSource::Attempts {
        cells.push(metrics.attempts.unwrap_or(0).to_string());
    }
    cells.push(metrics.tokens_in.to_string());
    cells.push(metrics.tokens_out.to_string());
    cells.push(metrics.cached_tokens_in.to_string());
    cells.push(metrics.cost_usd.to_string());
    cells.push(
        metrics
            .latency_ms_avg
            .map(|value| value.to_string())
            .unwrap_or_default(),
    );
    cells.push(
        metrics
            .latency_ms_max
            .map(|value| value.to_string())
            .unwrap_or_default(),
    );
    cells.join(",")
}

fn report_csv(report: &AnalyticsReport) -> String {
    let mut out = String::new();
    out.push_str(&csv_header(report));
    out.push_str("\r\n");
    for row in &report.rows {
        out.push_str(&csv_row(row, report));
        out.push_str("\r\n");
    }
    out
}

#[allow(dead_code)]
fn args_from_query(query: &str) -> Result<AnalyticsArgs, RouterError> {
    let map = crate::router::parse_query(query);
    let limit = match map.get("limit") {
        Some(text) => Some(text.parse::<i64>().map_err(|_| {
            invalid_field("limit", format!("`limit` must be an integer, got {text:?}"))
        })?),
        None => None,
    };
    Ok(AnalyticsArgs {
        source: map.get("source").cloned(),
        range: map.get("range").cloned(),
        from: map.get("from").cloned(),
        to: map.get("to").cloned(),
        bucket: map.get("bucket").cloned(),
        group_by: map.get("group_by").cloned(),
        order_by: map.get("order_by").cloned(),
        order: map.get("order").cloned(),
        limit,
        percentiles: map.get("percentiles").cloned(),
        model: map.get("model").cloned(),
        kind: map.get("kind").cloned(),
        request_kind: map.get("request_kind").cloned(),
        status: map.get("status").cloned(),
        wire_format: map.get("wire_format").cloned(),
        error_code: map.get("error_code").cloned(),
        plugin_id: map.get("plugin_id").cloned(),
        provider: map.get("provider").cloned(),
        provider_model: map.get("provider_model").cloned(),
        entry: map.get("entry").cloned(),
        format: map.get("format").cloned(),
    })
}

/// REST CSV export middleware for `GET /api/v1/admin/analytics`: `?format=csv` or
/// `Accept: text/csv` returns the same query as RFC 4180 CSV (D251); `format=json`
/// overrides `Accept` and falls through to the JSON admin op.
#[allow(dead_code)]
pub(crate) async fn analytics_csv_middleware(
    State(control): State<Arc<Control>>,
    request: Request,
    next: Next,
) -> Response {
    if request.method() != axum::http::Method::GET
        || request.uri().path() != "/api/v1/admin/analytics"
    {
        return next.run(request).await;
    }
    let query = request.uri().query().unwrap_or_default().to_string();
    let map = crate::router::parse_query(&query);
    let accept_csv = request
        .headers()
        .get(header::ACCEPT)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.to_ascii_lowercase().contains("text/csv"));
    let format = map.get("format").map(String::as_str);
    if let Some(format) = format
        && !matches!(format, "json" | "csv")
    {
        let error = invalid_field(
            "format",
            format!("`format` must be json or csv, got {format:?}"),
        );
        tracing::info!(
            op = "admin_analytics_query",
            surface = "rest",
            ok = false,
            error_code = %error.code,
            "admin op"
        );
        return crate::router::error_response(&error);
    }
    let csv = match format {
        Some("csv") => true,
        Some("json") => false,
        _ => accept_csv,
    };
    if !csv {
        return next.run(request).await;
    }
    let result = match args_from_query(&query) {
        Ok(args) => control.analytics_csv(&args).await,
        Err(error) => Err(error),
    }
    .map(|body| {
        (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"analytics.csv\"".to_string(),
                ),
                (
                    header::HeaderName::from_static("x-content-type-options"),
                    "nosniff".to_string(),
                ),
            ],
            body,
        )
            .into_response()
    });
    match &result {
        Ok(_) => tracing::info!(
            op = "admin_analytics_query",
            surface = "rest",
            ok = true,
            "admin op"
        ),
        Err(error) => tracing::info!(
            op = "admin_analytics_query",
            surface = "rest",
            ok = false,
            error_code = %error.code,
            "admin op"
        ),
    }
    result.unwrap_or_else(|error| crate::router::error_response(&error))
}

impl Control {
    /// Parses the args and runs the blocking SQLite analytics query on the blocking pool
    /// (M3: a 3 s query must not stall a Tokio worker thread).
    async fn analytics_report(
        &self,
        args: &AnalyticsArgs,
        now_ms: i64,
        limit_override: Option<i64>,
    ) -> Result<AnalyticsReport, RouterError> {
        validate_format(args)?;
        let input = AnalyticsInput::from(args);
        let mut query = AnalyticsQuery::parse(&input, now_ms).map_err(analytics_error)?;
        if let Some(limit) = limit_override {
            query.limit = limit;
        }
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || db.analytics_query(&query))
            .await
            .map_err(|error| {
                RouterError::new(ErrorKind::Internal, format!("analytics task: {error}"))
            })?
            .map_err(analytics_error)
    }

    /// RFC 4180 CSV (CRLF) of the analytics query, capped at 50,000 rows (D251); REST only.
    pub(crate) async fn analytics_csv(&self, args: &AnalyticsArgs) -> Result<String, RouterError> {
        self.analytics_csv_with_limit(args, ANALYTICS_CSV_MAX_ROWS)
            .await
    }

    /// [`analytics_csv`] with an explicit row cap (tests exercise truncation cheaply).
    pub(crate) async fn analytics_csv_with_limit(
        &self,
        args: &AnalyticsArgs,
        limit: i64,
    ) -> Result<String, RouterError> {
        let report = self
            .analytics_report(args, crate::plugins::now_ms(), Some(limit))
            .await?;
        Ok(report_csv(&report))
    }

    #[admin_op(mcp = "admin_analytics_query", method = "GET", path = "/analytics")]
    /// Query usage analytics (tokens, cost, latency, errors) over requests or attempts,
    /// grouped by up to two dimensions and optionally bucketed by hour/day/week/month;
    /// returns flat rows plus filter-wide totals.
    async fn analytics_query(&self, args: AnalyticsArgs) -> Result<Value, RouterError> {
        let report = self
            .analytics_report(&args, crate::plugins::now_ms(), None)
            .await?;
        Ok(report_json(&report))
    }
}

/// Public helper for tests/parsing: parses an RFC 3339 or unix-ms timestamp.
pub fn parse_analytics_timestamp(text: &str) -> Option<i64> {
    parse_timestamp_ms(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use atomic_router_provider_host::{HostConfig, ProviderHost};
    use atomic_router_shared::surface::{
        AttemptKind, AttemptStatus, RequestKind, RequestStatus, WireFormat,
    };
    use atomic_router_store::Db;
    use atomic_router_store::analytics::AnalyticsBucket;
    use atomic_router_store::rows::{AttemptRow, RequestRow};

    fn control() -> (tempfile::TempDir, Control) {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Arc::new(Db::open(&dir.path().join("router.sqlite3")).expect("db"));
        let host = Arc::new(
            ProviderHost::new(
                HostConfig {
                    cpu_budget_ms: 5_000,
                    memory_mib: 256,
                    max_instances: 8,
                    describe_ms: 5_000,
                    install_ms: 30_000,
                    sync_ms: 180_000,
                    tool_run_ms: 60_000,
                    media_ms: 300_000,
                    decision_ms: 30_000,
                    audio_ms: 300_000,
                    embedding_ms: 30_000,
                    total_ms: 600_000,
                },
                db.clone(),
            )
            .expect("host"),
        );
        let control = Control::new(
            db,
            host,
            dir.path().to_path_buf(),
            "token".to_string(),
            64 * 1024 * 1024,
            10_000,
            10 * 1024 * 1024,
            0.0,
            "month".to_string(),
            Arc::new(std::sync::atomic::AtomicU64::new(0)),
        );
        (dir, control)
    }

    fn request(id: &str, started_at: i64, model: &str, cost: f64) -> RequestRow {
        RequestRow {
            id: id.to_string(),
            started_at,
            finished_at: started_at + 50,
            kind: RequestKind::Chat,
            wire_format: WireFormat::OpenaiChat,
            model: Some(model.to_string()),
            status: RequestStatus::Ok,
            http_status: Some(200),
            latency_ms: 50,
            tokens_in: 10,
            tokens_out: 5,
            cached_tokens_in: 2,
            cost_usd: cost,
            error_code: None,
            error_message: None,
            attempts: 1,
            tool_rounds: 0,
            prompt_tokens_router: None,
            prompt_tokens_merged_tools: None,
            prompt_tokens_client: None,
            media_output: None,
        }
    }

    fn attempt(id: &str, request_id: &str, started_at: i64, cost: f64) -> AttemptRow {
        AttemptRow {
            id: id.to_string(),
            request_id: request_id.to_string(),
            attempt_index: 0,
            kind: AttemptKind::Model,
            plugin_id: Some("local:a".to_string()),
            provider_model: Some("provider-model".to_string()),
            entry: None,
            status: AttemptStatus::Ok,
            http_status: None,
            latency_ms: 40,
            tokens_in: 10,
            tokens_out: 5,
            cached_tokens_in: 2,
            cost_usd: cost,
            usage: None,
            error_code: None,
            error_message: None,
            started_at,
        }
    }

    fn base_args(source: &str) -> AnalyticsArgs {
        AnalyticsArgs {
            source: Some(source.to_string()),
            range: None,
            from: Some("2026-12-01T00:00:00Z".to_string()),
            to: Some("2026-12-03T00:00:00Z".to_string()),
            bucket: Some("day".to_string()),
            group_by: Some("model".to_string()),
            order_by: Some("bucket_start".to_string()),
            order: Some("asc".to_string()),
            limit: None,
            percentiles: None,
            model: None,
            kind: None,
            request_kind: None,
            status: None,
            wire_format: None,
            error_code: None,
            plugin_id: None,
            provider: None,
            provider_model: None,
            entry: None,
            format: None,
        }
    }

    #[tokio::test]
    async fn analytics_op_returns_rows_totals_and_percentiles() {
        let (_dir, control) = control();
        let day1 = 1_800_000_000_000i64; // 2026-12-15-ish, both within the range below
        let from = day1 - 3_600_000;
        let to = day1 + 86_400_000 + 3_600_000;
        for (index, latency) in [10i64, 20, 30, 40, 50].iter().enumerate() {
            let mut request = request(
                &format!("req-{index}"),
                day1 + index as i64 * 1000,
                "m1",
                0.001,
            );
            request.latency_ms = *latency;
            let attempt = attempt(
                &format!("att-{index}"),
                &format!("req-{index}"),
                day1 + index as i64 * 1000,
                0.001,
            );
            control.db.insert_request(&request, &[attempt]).unwrap();
        }
        let mut args = base_args("requests");
        args.from = Some(from.to_string());
        args.to = Some(to.to_string());
        args.group_by = None;
        args.percentiles = Some("p50,p95,p99".to_string());
        let value = control.analytics_query(args).await.expect("op");
        assert_eq!(value["source"], "requests");
        assert_eq!(value["currency"], "USD");
        assert_eq!(value["row_count"], 1);
        assert_eq!(value["totals"]["requests"], 5);
        assert_eq!(value["totals"]["latency_ms_max"], 50);
        assert_eq!(value["totals"]["latency_ms_p50"], 30.0);
        assert_eq!(value["totals"]["latency_ms_p95"], 50.0);
        assert_eq!(value["rows"][0]["latency_ms_p99"], 50.0);
        assert!(value["from"].as_str().unwrap().ends_with('Z'));
        assert!(!value.as_object().unwrap().contains_key("attempts"));
    }

    #[tokio::test]
    async fn analytics_op_attempts_adds_attempts_and_requests() {
        let (_dir, control) = control();
        let ts = 1_800_000_000_000i64;
        let mut request = request("req-a", ts, "m1", 0.002);
        request.attempts = 2;
        let a = attempt("att-a", "req-a", ts, 0.001);
        let mut b = attempt("att-b", "req-a", ts, 0.001);
        b.attempt_index = 1;
        b.plugin_id = Some("local:b".to_string());
        control.db.insert_request(&request, &[a, b]).unwrap();
        // A nested attempt added later updates the attempts rollup too.
        let mut nested = attempt("att-c", "req-a", ts, 0.0);
        nested.attempt_index = 2;
        nested.kind = AttemptKind::Tool;
        nested.entry = Some("tool_x".to_string());
        control.db.insert_attempts(&[nested]).unwrap();
        let mut args = base_args("attempts");
        args.from = Some((ts - 1000).to_string());
        args.to = Some((ts + 1000).to_string());
        args.bucket = None;
        args.group_by = Some("plugin_id".to_string());
        let value = control.analytics_query(args).await.expect("op");
        assert_eq!(value["row_count"], 2);
        assert_eq!(value["totals"]["attempts"], 3);
        let rows = value["rows"].as_array().unwrap();
        // Grouped by plugin_id: local:a owns the two model attempts + the nested tool
        // attempt; local:b owns the failover attempt.
        let a_row = rows
            .iter()
            .find(|row| row["plugin_id"] == "local:a")
            .expect("local:a row");
        let b_row = rows
            .iter()
            .find(|row| row["plugin_id"] == "local:b")
            .expect("local:b row");
        assert_eq!(a_row["attempts"], 2);
        assert_eq!(a_row["requests"], 2);
        assert_eq!(b_row["attempts"], 1);
        assert_eq!(b_row["requests"], 1);
    }

    #[tokio::test]
    async fn analytics_op_errors_carry_details_field() {
        let (_dir, control) = control();
        let mut args = base_args("requests");
        args.group_by = Some("model,kind,status".to_string());
        let error = control.analytics_query(args).await.unwrap_err();
        assert_eq!(error.kind, ErrorKind::InvalidRequest);
        assert_eq!(error.details.unwrap()["field"], "group_by");

        let mut args = base_args("attempts");
        args.group_by = Some("model".to_string());
        let error = control.analytics_query(args).await.unwrap_err();
        assert_eq!(error.details.unwrap()["field"], "group_by");

        let mut args = base_args("attempts");
        args.group_by = None;
        args.percentiles = Some("p95".to_string());
        let error = control.analytics_query(args).await.unwrap_err();
        assert_eq!(error.details.unwrap()["field"], "percentiles");

        let mut args = base_args("requests");
        args.format = Some("xml".to_string());
        let error = control.analytics_query(args).await.unwrap_err();
        assert_eq!(error.details.unwrap()["field"], "format");

        let mut args = base_args("requests");
        args.order_by = Some("nope".to_string());
        let error = control.analytics_query(args).await.unwrap_err();
        assert_eq!(error.details.unwrap()["field"], "order_by");
    }

    #[tokio::test]
    async fn analytics_csv_has_crlf_header_and_formula_safety() {
        let (_dir, control) = control();
        let ts = 1_800_000_000_000i64;
        let req_x = request("req-x", ts, "=evil", 0.5);
        let att_x = attempt("att-x", "req-x", ts, 0.5);
        control.db.insert_request(&req_x, &[att_x]).unwrap();
        let mut args = base_args("requests");
        args.from = Some((ts - 1000).to_string());
        args.to = Some((ts + 1000).to_string());
        args.bucket = Some("none".to_string());
        args.group_by = Some("model".to_string());
        let csv = control.analytics_csv(&args).await.expect("csv");
        assert!(csv.ends_with("\r\n"));
        let mut lines = csv.split("\r\n");
        assert_eq!(
            lines.next().unwrap(),
            "bucket_start,model,requests,errors,error_rate,tokens_in,tokens_out,cached_tokens_in,cost_usd,latency_ms_avg,latency_ms_max"
        );
        let row = lines.next().unwrap();
        assert!(row.contains(",'=evil,"), "{row}");
        assert!(row.contains(",0.5,"), "{row}");

        // Leading whitespace/tab/CR before a sigil is guarded too (L7).
        for (index, model) in [" =evil", "\t=evil", "\r=evil"].iter().enumerate() {
            let id = format!("req-ws-{index}");
            let att_id = format!("att-ws-{index}");
            let req_ws = request(&id, ts + 1 + index as i64, model, 0.1);
            let att_ws = attempt(&att_id, &id, ts + 1 + index as i64, 0.1);
            control.db.insert_request(&req_ws, &[att_ws]).unwrap();
            let mut args = base_args("requests");
            args.from = Some((ts - 1000).to_string());
            args.to = Some((ts + 1000).to_string());
            args.bucket = Some("none".to_string());
            args.group_by = Some("model".to_string());
            let csv = control.analytics_csv(&args).await.expect("csv");
            assert!(csv.contains("'="), "escaped {model:?}: {csv:?}");
        }
    }

    #[tokio::test]
    async fn analytics_args_schema_exposes_enums() {
        let schema = serde_json::to_value(schemars::schema_for!(AnalyticsArgs)).unwrap();
        let props = &schema["properties"];
        assert_eq!(props["source"]["enum"], json!(["requests", "attempts"]));
        assert_eq!(
            props["bucket"]["enum"],
            json!(["none", "hour", "day", "week", "month"])
        );
        assert_eq!(props["order"]["enum"], json!(["asc", "desc"]));
        assert!(props["limit"]["description"].is_string());
    }

    #[test]
    fn parse_analytics_timestamp_accepts_both_forms() {
        assert_eq!(
            parse_analytics_timestamp("2026-12-26T00:00:00Z"),
            Some(1_798_243_200_000)
        );
        assert_eq!(
            parse_analytics_timestamp("1798243200000"),
            Some(1_798_243_200_000)
        );
        assert_eq!(parse_analytics_timestamp("nope"), None);
    }

    #[tokio::test]
    async fn analytics_middleware_serves_csv_json_and_errors() {
        use tower::ServiceExt;
        let (_dir, control) = control();
        let ts = 1_800_000_000_000i64;
        let request_row = request("req-http", ts, "m-http", 0.25);
        let attempt_row = attempt("att-http", "req-http", ts, 0.25);
        control
            .db
            .insert_request(&request_row, &[attempt_row])
            .unwrap();
        let control = Arc::new(control);
        let app = axum::Router::new()
            .route(
                "/api/v1/admin/analytics",
                axum::routing::get(Control::__admin_op_analytics_query_handler),
            )
            .layer(axum::middleware::from_fn_with_state(
                control.clone(),
                analytics_csv_middleware,
            ))
            .with_state(control.clone());
        let base = format!(
            "/api/v1/admin/analytics?from={}&to={}&group_by=model&bucket=none",
            ts - 1000,
            ts + 1000
        );

        // ?format=csv → attachment CSV with CRLF.
        let response = app
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .uri(format!("{base}&format=csv"))
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        assert_eq!(
            response.headers().get(header::CONTENT_TYPE).unwrap(),
            "text/csv; charset=utf-8"
        );
        assert_eq!(
            response.headers().get(header::CONTENT_DISPOSITION).unwrap(),
            "attachment; filename=\"analytics.csv\""
        );
        assert_eq!(
            response.headers().get("x-content-type-options").unwrap(),
            "nosniff"
        );
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let text = String::from_utf8(body.to_vec()).unwrap();
        assert!(text.starts_with("bucket_start,model,requests,"), "{text}");
        assert!(text.contains("\r\n"));
        assert!(text.contains(",m-http,"));

        // Accept: text/csv → CSV too.
        let response = app
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .uri(base.clone())
                    .header(header::ACCEPT, "text/csv")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            response.headers().get(header::CONTENT_TYPE).unwrap(),
            "text/csv; charset=utf-8"
        );

        // format=json overrides Accept: text/csv and returns the JSON response.
        let response = app
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .uri(format!("{base}&format=json"))
                    .header(header::ACCEPT, "text/csv")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        assert_eq!(
            response.headers().get(header::CONTENT_TYPE).unwrap(),
            "application/json"
        );
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let value: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value["totals"]["requests"], 1);
        assert_eq!(value["rows"][0]["model"], "m-http");

        // Bad format → 400 invalid_request with details.field = format.
        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .uri(format!("{base}&format=xml"))
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), axum::http::StatusCode::BAD_REQUEST);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let value: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value["error"]["details"]["field"], "format");
    }

    #[tokio::test]
    async fn analytics_mcp_call_matches_op_json() {
        let (_dir, control) = control();
        let ts = 1_800_000_000_000i64;
        let request_row = request("req-mcp", ts, "m-mcp", 0.5);
        let attempt_row = attempt("att-mcp", "req-mcp", ts, 0.5);
        control
            .db
            .insert_request(&request_row, &[attempt_row])
            .unwrap();
        let mut args = base_args("requests");
        args.from = Some((ts - 1000).to_string());
        args.to = Some((ts + 1000).to_string());
        args.bucket = Some("none".to_string());
        args.group_by = Some("model".to_string());
        let direct = control.analytics_query(args).await.expect("op");
        let via_mcp = Control::__admin_op_analytics_query_call(
            &control,
            json!({
                "source": "requests",
                "from": (ts - 1000).to_string(),
                "to": (ts + 1000).to_string(),
                "bucket": "none",
                "group_by": "model"
            }),
        )
        .await
        .expect("mcp call");
        let mut direct = direct;
        let mut via_mcp = via_mcp;
        direct.as_object_mut().unwrap().remove("generated_at");
        via_mcp.as_object_mut().unwrap().remove("generated_at");
        assert_eq!(direct, via_mcp);
        assert_eq!(via_mcp["totals"]["requests"], 1);
        assert_eq!(via_mcp["rows"][0]["model"], "m-mcp");
    }

    #[test]
    fn bucket_enum_is_public() {
        assert_eq!(AnalyticsBucket::Hour.as_str(), "hour");
    }

    #[test]
    fn csv_escape_guards_leading_whitespace_tab_and_cr() {
        assert_eq!(csv_escape("=evil"), "'=evil");
        assert_eq!(csv_escape(" =evil"), "' =evil");
        assert_eq!(csv_escape("\t=evil"), "'\t=evil");
        assert_eq!(csv_escape("\r=evil"), "\"'\r=evil\"");
        assert_eq!(csv_escape("\tplain"), "'\tplain");
        assert_eq!(csv_escape("plain"), "plain");
    }

    #[test]
    fn analytics_timeout_error_carries_production_deadline_envelope() {
        let error = analytics_error(AnalyticsError::Timeout);
        assert_eq!(error.kind, ErrorKind::Timeout);
        assert_eq!(error.status, 504);
        assert_eq!(
            error.details.as_ref().unwrap()["deadline"],
            "analytics_query_ms"
        );
    }

    #[tokio::test]
    async fn analytics_csv_limits_rows_with_explicit_cap() {
        let (_dir, control) = control();
        let ts = 1_800_000_000_000i64;
        for (index, model) in ["m1", "m2", "m3"].iter().enumerate() {
            let request = request(&format!("req-{index}"), ts + index as i64, model, 0.1);
            let attempt = attempt(&format!("att-{index}"), &format!("req-{index}"), ts, 0.1);
            control.db.insert_request(&request, &[attempt]).unwrap();
        }
        let mut args = base_args("requests");
        args.from = Some((ts - 1000).to_string());
        args.to = Some((ts + 1000).to_string());
        args.bucket = Some("none".to_string());
        args.group_by = Some("model".to_string());
        let csv = control
            .analytics_csv_with_limit(&args, 2)
            .await
            .expect("csv");
        assert_eq!(csv.lines().count(), 3, "header + 2 rows: {csv}");
        assert!(csv.ends_with("\r\n"));
    }

    #[tokio::test]
    async fn analytics_queries_can_run_concurrently() {
        let (_dir, control) = control();
        let ts = 1_800_000_000_000i64;
        let request = request("req-c", ts, "m1", 0.1);
        let attempt = attempt("att-c", "req-c", ts, 0.1);
        control.db.insert_request(&request, &[attempt]).unwrap();
        let mut args = base_args("requests");
        args.from = Some((ts - 1000).to_string());
        args.to = Some((ts + 1000).to_string());
        let mut attempts = base_args("attempts");
        attempts.group_by = Some("plugin_id".to_string());
        attempts.order_by = Some("bucket_start".to_string());
        let (a, b) = tokio::join!(
            control.analytics_query(args),
            control.analytics_query(attempts)
        );
        assert!(a.is_ok(), "{a:?}");
        assert!(b.is_ok(), "{b:?}");
    }
}
