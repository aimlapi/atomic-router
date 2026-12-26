//! Retention prune: delete requests older than the retention window (attempts cascade)
//! at boot and every 24 h; `retention_days = 0` keeps forever (data-shapes §1/§2, D68,
//! D89). Hourly analytics rollups are pruned independently by
//! `[telemetry] analytics_retention_days` (0 = forever, D251).

use std::sync::Arc;
use std::time::Duration;
use std::time::{SystemTime, UNIX_EPOCH};

use atomic_router_store::Db;

use crate::Telemetry;

/// One day in milliseconds.
pub const DAY_MS: i64 = 24 * 60 * 60 * 1000;

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

/// Deletes requests with `started_at < now_ms - retention_days * DAY_MS`; their attempts
/// cascade through the foreign key. `retention_days <= 0` keeps everything (D68).
pub fn prune_records(
    db: &Db,
    retention_days: i64,
    now_ms: i64,
) -> atomic_router_store::Result<usize> {
    if retention_days <= 0 {
        return Ok(0);
    }
    let cutoff = now_ms.saturating_sub(retention_days.saturating_mul(DAY_MS));
    db.prune_records_before(cutoff)
}

fn prune_and_log(db: &Db, retention_days: i64, telemetry: &Telemetry) -> usize {
    match prune_records(db, retention_days, now_ms()) {
        Ok(removed) => {
            tracing::info!(
                removed,
                retention_days,
                dropped = telemetry.dropped(),
                "telemetry retention prune"
            );
            removed
        }
        Err(error) => {
            tracing::warn!(error = %error, "telemetry retention prune failed");
            0
        }
    }
}

/// Runs the boot prune once (data-shapes §2 bootstrap; D68) and logs the removed count
/// plus the process-lifetime telemetry drop counter (D89). A store error warns and boot
/// continues.
pub fn prune_at_boot(db: &Db, retention_days: i64, telemetry: &Telemetry) -> usize {
    prune_and_log(db, retention_days, telemetry)
}

/// Deletes hourly rollup rows with `hour < hour_key(now_ms - analytics_retention_days
/// * DAY_MS)`; `analytics_retention_days <= 0` keeps every rollup (D251).
pub fn prune_rollups(
    db: &Db,
    analytics_retention_days: i64,
    now_ms: i64,
) -> atomic_router_store::Result<usize> {
    if analytics_retention_days <= 0 {
        return Ok(0);
    }
    let cutoff = now_ms.saturating_sub(analytics_retention_days.saturating_mul(DAY_MS));
    let cutoff_hour = atomic_router_store::analytics::hour_key(cutoff);
    db.prune_rollups_before(&cutoff_hour)
}

fn prune_rollups_and_log(db: &Db, analytics_retention_days: i64) -> usize {
    match prune_rollups(db, analytics_retention_days, now_ms()) {
        Ok(removed) => {
            tracing::info!(removed, analytics_retention_days, "analytics rollup prune");
            removed
        }
        Err(error) => {
            tracing::warn!(error = %error, "analytics rollup prune failed");
            0
        }
    }
}

/// Runs the boot rollup prune once (`[telemetry] analytics_retention_days`, D251). A
/// store error warns and boot continues.
pub fn prune_rollups_at_boot(db: &Db, analytics_retention_days: i64) -> usize {
    prune_rollups_and_log(db, analytics_retention_days)
}

/// Spawns the 24 h analytics rollup retention task (D251), independent of raw retention.
pub fn spawn_rollups_daily(db: Arc<Db>, analytics_retention_days: i64) {
    tokio::spawn(async move {
        let day = Duration::from_millis(DAY_MS as u64);
        let mut interval = tokio::time::interval_at(tokio::time::Instant::now() + day, day);
        loop {
            interval.tick().await;
            prune_rollups_and_log(&db, analytics_retention_days);
        }
    });
}

/// Spawns the 24 h retention task (D68): prunes once a day and logs the removed count
/// with the telemetry drop counter (D89).
pub fn spawn_daily(db: Arc<Db>, retention_days: i64, telemetry: Arc<Telemetry>) {
    tokio::spawn(async move {
        let day = Duration::from_millis(DAY_MS as u64);
        let mut interval = tokio::time::interval_at(tokio::time::Instant::now() + day, day);
        loop {
            interval.tick().await;
            prune_and_log(&db, retention_days, &telemetry);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use atomic_router_shared::surface::{
        AttemptKind, AttemptStatus, RequestKind, RequestStatus, WireFormat,
    };
    use atomic_router_store::rows::{AttemptRow, RequestRow};

    fn request(id: &str, started_at: i64) -> RequestRow {
        RequestRow {
            id: id.to_string(),
            started_at,
            finished_at: started_at + 5,
            kind: RequestKind::Chat,
            wire_format: WireFormat::OpenaiChat,
            model: Some("test-chat".to_string()),
            status: RequestStatus::Ok,
            http_status: Some(200),
            latency_ms: 5,
            tokens_in: 1,
            tokens_out: 2,
            cached_tokens_in: 0,
            cost_usd: 0.0,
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

    fn attempt(request_id: &str, started_at: i64) -> AttemptRow {
        AttemptRow {
            id: format!("{request_id}-a"),
            request_id: request_id.to_string(),
            attempt_index: 0,
            kind: AttemptKind::Model,
            plugin_id: Some("local:x".to_string()),
            provider_model: Some("test-chat".to_string()),
            entry: None,
            status: AttemptStatus::Ok,
            http_status: None,
            latency_ms: 5,
            tokens_in: 1,
            tokens_out: 2,
            cached_tokens_in: 0,
            cost_usd: 0.0,
            usage: None,
            error_code: None,
            error_message: None,
            started_at,
        }
    }

    #[test]
    fn prune_removes_old_requests_and_cascades_attempts() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Db::open(&dir.path().join("router.sqlite3")).expect("db");
        let now = 100 * DAY_MS;
        let old = now - 31 * DAY_MS;
        let recent = now - 29 * DAY_MS;
        db.insert_request(&request("old", old), &[attempt("old", old)])
            .unwrap();
        db.insert_request(&request("recent", recent), &[attempt("recent", recent)])
            .unwrap();

        let removed = prune_records(&db, 30, now).expect("prune");
        assert_eq!(removed, 1);
        assert!(db.get_record("old").unwrap().is_none());
        assert!(db.get_record("recent").unwrap().is_some());
        assert!(db.list_attempts("old").unwrap().is_empty());
        assert_eq!(db.list_attempts("recent").unwrap().len(), 1);
    }

    #[test]
    fn rollup_prune_uses_its_own_retention_and_zero_keeps_forever() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Db::open(&dir.path().join("router.sqlite3")).expect("db");
        let now = 100 * DAY_MS;
        let old = now - 401 * DAY_MS;
        let recent = now - 399 * DAY_MS;
        db.insert_request(&request("old", old), &[attempt("old", old)])
            .unwrap();
        db.insert_request(&request("recent", recent), &[attempt("recent", recent)])
            .unwrap();

        // `analytics_retention_days = 0` keeps every rollup row.
        assert_eq!(prune_rollups(&db, 0, now).expect("prune"), 0);
        // Raw prune does not cascade to the rollups.
        assert_eq!(prune_records(&db, 30, now).expect("raw prune"), 2);
        let rows: i64 = db
            .reader()
            .query_row("SELECT COUNT(*) FROM analytics_requests_hourly", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(rows, 2);

        // 400-day rollup retention deletes the old hour only.
        let removed = prune_rollups(&db, 400, now).expect("rollup prune");
        assert!(removed >= 1);
        let old_left: i64 = db
            .reader()
            .query_row(
                "SELECT COUNT(*) FROM analytics_requests_hourly WHERE hour = ?1",
                [atomic_router_store::analytics::hour_key(old)],
                |r| r.get(0),
            )
            .unwrap();
        let recent_left: i64 = db
            .reader()
            .query_row(
                "SELECT COUNT(*) FROM analytics_requests_hourly WHERE hour = ?1",
                [atomic_router_store::analytics::hour_key(recent)],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(old_left, 0);
        assert_eq!(recent_left, 1);
    }

    #[test]
    fn zero_retention_days_keeps_everything() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Db::open(&dir.path().join("router.sqlite3")).expect("db");
        let now = 100 * DAY_MS;
        let ancient = 1;
        db.insert_request(&request("old", ancient), &[attempt("old", ancient)])
            .unwrap();
        assert_eq!(prune_records(&db, 0, now).expect("prune"), 0);
        assert!(db.get_record("old").unwrap().is_some());
        assert_eq!(db.list_attempts("old").unwrap().len(), 1);
    }
}
