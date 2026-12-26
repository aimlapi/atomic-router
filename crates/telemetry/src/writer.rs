//! Bounded telemetry channel, writer task, drop counter and record assembly
//! (data-shapes §1/§8, D55, D68, D89, D105, D109).

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use atomic_router_provider_host::{AttemptSink, CallContext, NestedAttempt};
use atomic_router_shared::price::Price;
use atomic_router_shared::surface::{
    AttemptKind, AttemptStatus, RequestKind, RequestStatus, WireFormat,
};
use atomic_router_store::Db;
use atomic_router_store::rows::{AttemptRow, RequestRow};
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::cost::{Usage, compute_cost};

/// One attempt before cost/token aggregation and id assignment.
#[derive(Debug, Clone)]
pub struct AttemptDraft {
    /// `request_attempts.attempt_index`: allocated from the request's shared counter in
    /// occurrence order (outer attempt first, then nested calls, D148).
    pub attempt_index: i64,
    pub kind: AttemptKind,
    pub plugin_id: Option<String>,
    pub provider_model: Option<String>,
    pub entry: Option<String>,
    pub status: AttemptStatus,
    pub http_status: Option<i64>,
    pub latency_ms: i64,
    pub usage: Option<Usage>,
    /// The effective price row observed at attempt time (for cost computation).
    pub price: Option<Price>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub started_at: i64,
}

/// Estimated prompt-token breakdown for chat records (D140): serialized-JSON length / 4
/// of the injected router instruction, the catalog-added tools, and the client payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PromptBreakdown {
    pub router_prompt: i64,
    pub merged_tools: i64,
    pub client: i64,
}

/// One request record before aggregation.
#[derive(Debug, Clone)]
pub struct RequestDraft {
    pub id: String,
    pub started_at: i64,
    pub finished_at: i64,
    pub kind: RequestKind,
    pub wire_format: WireFormat,
    pub model: Option<String>,
    pub status: RequestStatus,
    pub http_status: Option<i64>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub tool_rounds: i64,
    /// `Some` for chat records; `None` for every other kind (D140).
    pub prompt_breakdown: Option<PromptBreakdown>,
    /// Media output URLs/metadata for media entry invocations (D143).
    pub media_output: Option<serde_json::Value>,
    pub attempts: Vec<AttemptDraft>,
}

/// `error_message` is capped at 512 chars and never contains content or secrets.
pub fn truncate_message(message: &str) -> String {
    message.chars().take(512).collect()
}

/// Builds the request row and its attempt rows: UUIDv7 attempt ids, token/cost sums
/// over attempts and terminal outcome fields as passed (D105, D109).
pub fn build_record(draft: &RequestDraft) -> (RequestRow, Vec<AttemptRow>) {
    let mut attempts = Vec::with_capacity(draft.attempts.len());
    let mut total_in: i64 = 0;
    let mut total_out: i64 = 0;
    let mut total_cached: i64 = 0;
    let mut total_cost = 0.0;
    let mut ordered: Vec<&AttemptDraft> = draft.attempts.iter().collect();
    ordered.sort_by_key(|attempt| attempt.attempt_index);
    for attempt in ordered {
        let usage = attempt.usage.clone().unwrap_or_default();
        let tokens_in = usage.input_tokens as i64;
        let tokens_out = usage.output_tokens as i64;
        let cached_tokens_in = usage.cached_tokens_in as i64;
        let cost_usd = match &attempt.price {
            Some(price) => compute_cost(price, &usage),
            None => 0.0,
        };
        total_in += tokens_in;
        total_out += tokens_out;
        total_cached += cached_tokens_in;
        total_cost += cost_usd;
        attempts.push(AttemptRow {
            id: Uuid::now_v7().to_string(),
            request_id: draft.id.clone(),
            attempt_index: attempt.attempt_index,
            kind: attempt.kind,
            plugin_id: attempt.plugin_id.clone(),
            provider_model: attempt.provider_model.clone(),
            entry: attempt.entry.clone(),
            status: attempt.status,
            http_status: attempt.http_status,
            latency_ms: attempt.latency_ms.max(0),
            tokens_in,
            tokens_out,
            cached_tokens_in,
            cost_usd,
            usage: Some(usage.measures_json()),
            error_code: attempt.error_code.clone(),
            error_message: attempt.error_message.as_deref().map(truncate_message),
            started_at: attempt.started_at,
        });
    }
    let request = RequestRow {
        id: draft.id.clone(),
        started_at: draft.started_at,
        finished_at: draft.finished_at,
        kind: draft.kind,
        wire_format: draft.wire_format,
        model: draft.model.clone(),
        status: draft.status,
        http_status: draft.http_status,
        latency_ms: (draft.finished_at - draft.started_at).max(0),
        tokens_in: total_in,
        tokens_out: total_out,
        cached_tokens_in: total_cached,
        cost_usd: total_cost,
        error_code: draft.error_code.clone(),
        error_message: draft.error_message.as_deref().map(truncate_message),
        attempts: attempts.len() as i64,
        tool_rounds: draft.tool_rounds,
        prompt_tokens_router: draft
            .prompt_breakdown
            .map(|breakdown| breakdown.router_prompt),
        prompt_tokens_merged_tools: draft
            .prompt_breakdown
            .map(|breakdown| breakdown.merged_tools),
        prompt_tokens_client: draft.prompt_breakdown.map(|breakdown| breakdown.client),
        media_output: draft.media_output.clone(),
    };
    (request, attempts)
}

/// Per-request buffer for nested `call-plugin` attempts (D148): the provider host emits
/// each nested attempt through the `AttemptSink` while the outer call runs; the request
/// recorder drains the buffer when it writes the request row.
#[derive(Default)]
pub struct AttemptBuffer {
    attempts: std::sync::Mutex<Vec<AttemptDraft>>,
}

impl AttemptBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Drains every buffered nested attempt in emission order.
    pub fn take(&self) -> Vec<AttemptDraft> {
        let mut attempts = self
            .attempts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        std::mem::take(&mut *attempts)
    }
}

impl AttemptSink for AttemptBuffer {
    fn record(&self, attempt: NestedAttempt) {
        self.attempts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(AttemptDraft {
                attempt_index: attempt.attempt_index,
                kind: attempt.kind,
                plugin_id: Some(attempt.plugin_id),
                provider_model: attempt.provider_model,
                entry: attempt.entry,
                status: attempt.status,
                http_status: attempt.http_status,
                latency_ms: attempt.latency_ms,
                usage: attempt.usage.map(|usage| Usage::from_json(&usage)),
                price: attempt.price,
                error_code: attempt.error_code,
                error_message: attempt.error_message,
                started_at: attempt.started_at,
            });
    }
}

/// Per-request call attribution: the host call context plus the nested attempt buffer it
/// emits into (D148). One per request; the recorder allocates each attempt index from it
/// and drains the nested attempts into `RequestDraft.attempts` before recording.
#[derive(Clone)]
pub struct CallTracker {
    pub context: CallContext,
    pub buffer: Arc<AttemptBuffer>,
}

impl CallTracker {
    /// Top-level context for `request_id` bounded by the request's `outer_deadline`.
    pub fn new(request_id: &str, outer_deadline: tokio::time::Instant) -> Self {
        let buffer = Arc::new(AttemptBuffer::new());
        let mut context = CallContext::new(request_id, Some(outer_deadline));
        context.telemetry_sink = Some(buffer.clone());
        Self { context, buffer }
    }

    /// Allocates the next attempt index (outer attempt first).
    pub fn next_attempt_index(&self) -> i64 {
        self.context.next_attempt_index()
    }

    /// Drains nested `call-plugin` attempts emitted so far.
    pub fn take_nested(&self) -> Vec<AttemptDraft> {
        self.buffer.take()
    }
}

/// The telemetry handle: a bounded channel to the writer task; a full queue drops the
/// record, counts it and logs `telemetry drop: queue full dropped=<n>` (D89, D109).
pub struct Telemetry {
    tx: mpsc::Sender<(RequestRow, Vec<AttemptRow>)>,
    dropped: Arc<AtomicU64>,
    /// Cost in micro-USD of records queued for the writer but not yet committed (D142):
    /// budget checks add it to the persisted spend so a sequential request cannot race
    /// the async writer.
    pending_micros: Arc<AtomicU64>,
}

/// USD → micro-USD (rounded, clamped, non-finite/negative = 0).
fn cost_micros(cost_usd: f64) -> u64 {
    if !cost_usd.is_finite() || cost_usd <= 0.0 {
        return 0;
    }
    (cost_usd * 1_000_000.0).round().min(u64::MAX as f64) as u64
}

fn release_pending(pending: &AtomicU64, micros: u64) {
    let mut current = pending.load(Ordering::SeqCst);
    loop {
        let next = current.saturating_sub(micros);
        match pending.compare_exchange_weak(current, next, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => return,
            Err(actual) => current = actual,
        }
    }
}

impl Telemetry {
    /// Starts the writer task for `db` with a bounded queue of `queue_capacity` records.
    pub fn start(db: Arc<Db>, queue_capacity: usize) -> Self {
        let (tx, mut rx) = mpsc::channel::<(RequestRow, Vec<AttemptRow>)>(queue_capacity.max(1));
        let pending_micros = Arc::new(AtomicU64::new(0));
        let writer_pending = Arc::clone(&pending_micros);
        tokio::spawn(async move {
            while let Some((request, attempts)) = rx.recv().await {
                let micros = cost_micros(request.cost_usd);
                if let Err(error) = db.insert_request(&request, &attempts) {
                    tracing::warn!(
                        request_id = %request.id,
                        error = %error,
                        "telemetry write failed"
                    );
                }
                release_pending(&writer_pending, micros);
            }
        });
        Self {
            tx,
            dropped: Arc::new(AtomicU64::new(0)),
            pending_micros,
        }
    }

    /// Hands one record to the writer without blocking; returns false when dropped.
    pub fn record(&self, draft: &RequestDraft) -> bool {
        let record = build_record(draft);
        let micros = cost_micros(record.0.cost_usd);
        self.pending_micros.fetch_add(micros, Ordering::SeqCst);
        match self.tx.try_send(record) {
            Ok(()) => true,
            Err(_) => {
                release_pending(&self.pending_micros, micros);
                let dropped = self.dropped.fetch_add(1, Ordering::SeqCst) + 1;
                tracing::warn!("telemetry drop: queue full dropped={dropped}");
                false
            }
        }
    }

    /// Total records dropped since start.
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::SeqCst)
    }

    /// Cost in USD of records queued for the writer but not yet persisted (D142); budget
    /// checks add it to `spent_since` so sequential requests see spend immediately.
    pub fn pending_cost_usd(&self) -> f64 {
        self.pending_micros.load(Ordering::SeqCst) as f64 / 1_000_000.0
    }

    /// Shared micro-USD pending-spend counter (for `control`'s budget admin surface).
    pub fn pending_spend_micros(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.pending_micros)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use atomic_router_shared::price::PriceRule;

    fn price() -> Price {
        Price {
            currency: "USD".to_string(),
            rules: vec![
                PriceRule {
                    measure: "input_tokens".to_string(),
                    rate: 1.0,
                    per: 1000.0,
                },
                PriceRule {
                    measure: "output_tokens".to_string(),
                    rate: 2.0,
                    per: 1000.0,
                },
            ],
        }
    }

    #[test]
    fn build_record_aggregates_attempts() {
        let usage = Usage {
            input_tokens: 10,
            output_tokens: 5,
            ..Usage::default()
        };
        let draft = RequestDraft {
            id: "req-1".to_string(),
            started_at: 1000,
            finished_at: 1050,
            kind: RequestKind::Chat,
            wire_format: WireFormat::OpenaiChat,
            model: Some("test-chat".to_string()),
            status: RequestStatus::Ok,
            http_status: Some(200),
            error_code: None,
            error_message: None,
            tool_rounds: 0,
            prompt_breakdown: Some(PromptBreakdown {
                router_prompt: 120,
                merged_tools: 0,
                client: 10,
            }),
            media_output: None,
            attempts: vec![
                AttemptDraft {
                    attempt_index: 0,
                    kind: AttemptKind::Model,
                    plugin_id: Some("local:a".to_string()),
                    provider_model: Some("test-chat".to_string()),
                    entry: None,
                    status: AttemptStatus::Error,
                    http_status: Some(500),
                    latency_ms: 3,
                    usage: None,
                    price: Some(price()),
                    error_code: Some("upstream_error".to_string()),
                    error_message: Some("boom".to_string()),
                    started_at: 1000,
                },
                AttemptDraft {
                    attempt_index: 1,
                    kind: AttemptKind::Model,
                    plugin_id: Some("local:b".to_string()),
                    provider_model: Some("test-chat".to_string()),
                    entry: None,
                    status: AttemptStatus::Ok,
                    http_status: None,
                    latency_ms: 40,
                    usage: Some(usage),
                    price: Some(price()),
                    error_code: None,
                    error_message: None,
                    started_at: 1005,
                },
            ],
        };
        let (request, attempts) = build_record(&draft);
        assert_eq!(request.attempts, 2);
        assert_eq!(request.tokens_in, 10);
        assert_eq!(request.tokens_out, 5);
        assert!((request.cost_usd - 0.02).abs() < 1e-12);
        assert_eq!(request.latency_ms, 50);
        assert_eq!(request.prompt_tokens_router, Some(120));
        assert_eq!(request.prompt_tokens_merged_tools, Some(0));
        assert_eq!(request.prompt_tokens_client, Some(10));
        assert_eq!(attempts.len(), 2);
        assert_eq!(attempts[0].attempt_index, 0);
        assert_eq!(attempts[0].http_status, Some(500));
        assert_eq!(attempts[1].attempt_index, 1);
        assert!(attempts[1].id != attempts[0].id);
        assert_eq!(attempts[0].usage, Some(serde_json::json!({"measures": {}})));
    }

    #[tokio::test]
    async fn writer_task_upserts_analytics_rollups() {
        use atomic_router_store::analytics::{AnalyticsInput, AnalyticsQuery};
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Arc::new(Db::open(&dir.path().join("router.sqlite3")).expect("db"));
        let telemetry = Telemetry::start(db.clone(), 4);
        let started_at = 1_798_243_200_000i64;
        let draft = RequestDraft {
            id: "req-rollup".to_string(),
            started_at,
            finished_at: started_at + 50,
            kind: RequestKind::Chat,
            wire_format: WireFormat::OpenaiChat,
            model: Some("m-rollup".to_string()),
            status: RequestStatus::Ok,
            http_status: Some(200),
            error_code: None,
            error_message: None,
            tool_rounds: 0,
            prompt_breakdown: None,
            media_output: None,
            attempts: vec![
                AttemptDraft {
                    attempt_index: 0,
                    kind: AttemptKind::Model,
                    plugin_id: Some("local:a".to_string()),
                    provider_model: Some("pm".to_string()),
                    entry: None,
                    status: AttemptStatus::Error,
                    http_status: Some(500),
                    latency_ms: 10,
                    usage: None,
                    price: Some(price()),
                    error_code: Some("upstream_error".to_string()),
                    error_message: None,
                    started_at,
                },
                AttemptDraft {
                    attempt_index: 1,
                    kind: AttemptKind::Model,
                    plugin_id: Some("local:b".to_string()),
                    provider_model: Some("pm".to_string()),
                    entry: None,
                    status: AttemptStatus::Ok,
                    http_status: None,
                    latency_ms: 40,
                    usage: Some(Usage {
                        input_tokens: 10,
                        output_tokens: 5,
                        ..Usage::default()
                    }),
                    price: Some(price()),
                    error_code: None,
                    error_message: None,
                    started_at,
                },
            ],
        };
        assert!(telemetry.record(&draft));

        let mut input = AnalyticsInput {
            from: Some((started_at - 1000).to_string()),
            to: Some((started_at + 1000).to_string()),
            ..AnalyticsInput::default()
        };
        let query = AnalyticsQuery::parse(&input, started_at).unwrap();
        let mut report = None;
        for _ in 0..200 {
            let current = db.analytics_query(&query).expect("query");
            if current.totals.requests == 1 {
                report = Some(current);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        let report = report.expect("writer persisted rollup");
        assert_eq!(report.totals.requests, 1);
        assert_eq!(report.totals.cost_usd, 0.02);

        input.source = Some("attempts".to_string());
        let attempts_query = AnalyticsQuery::parse(&input, started_at).unwrap();
        let attempts = db.analytics_query(&attempts_query).expect("query");
        assert_eq!(attempts.totals.attempts, Some(2));
        assert_eq!(attempts.totals.errors, 1);
        assert_eq!(attempts.totals.requests, 2);
    }

    #[test]
    fn cost_micros_handles_edges() {
        assert_eq!(cost_micros(0.0), 0);
        assert_eq!(cost_micros(-1.0), 0);
        assert_eq!(cost_micros(f64::NAN), 0);
        assert_eq!(cost_micros(0.003), 3000);
        let pending = AtomicU64::new(5000);
        release_pending(&pending, 7000);
        assert_eq!(pending.load(Ordering::SeqCst), 0);
        release_pending(&pending, 1);
        assert_eq!(pending.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn truncate_message_caps_at_512_chars() {
        let long = "é".repeat(600);
        assert_eq!(truncate_message(&long).chars().count(), 512);
    }
}
