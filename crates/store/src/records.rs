//! Request records: `requests` and `request_attempts` (data-shapes §1/§8, D68, D105, D109).

use atomic_router_shared::surface::{RequestKind, RequestStatus};
use rusqlite::params;
use rusqlite::types::Value;

use crate::rows::{AttemptRow, RequestRow};
use crate::{Db, Result};

/// Filters for `admin_records_list` (data-shapes §6, D105).
#[derive(Debug, Clone, PartialEq)]
pub struct RecordFilter {
    /// Requested row cap; clamped to 1..=10_000 in `list_records` (admin JSON clamps to
    /// 500 in `control`; CSV uses up to 10_000, D142).
    pub limit: i64,
    /// Exclusive cursor `(started_at, id)` in `started_at DESC, id DESC` order.
    pub before: Option<(i64, String)>,
    pub model: Option<String>,
    /// Records requested under this alias name (`requests.model = alias`).
    pub alias: Option<String>,
    /// Records with at least one attempt served by this `plugin_id`.
    pub plugin: Option<String>,
    pub kind: Option<RequestKind>,
    pub status: Option<RequestStatus>,
}

impl Default for RecordFilter {
    fn default() -> Self {
        Self {
            limit: 50,
            before: None,
            model: None,
            alias: None,
            plugin: None,
            kind: None,
            status: None,
        }
    }
}

/// One grouped count/cost row for `admin_records_list` (`counts.by_*`, D141).
#[derive(Debug, Clone, PartialEq)]
pub struct RecordGroup {
    /// Model name, alias, or plugin id (model may be `None` for opaque records).
    pub key: Option<String>,
    pub requests: i64,
    pub cost_usd: f64,
}

/// Filter-wide totals and grouped counts for `admin_records_list` (D141).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RecordCounts {
    pub requests: i64,
    pub tokens_in: i64,
    pub tokens_out: i64,
    pub cached_tokens_in: i64,
    pub cost_usd: f64,
    pub by_model: Vec<RecordGroup>,
    pub by_alias: Vec<RecordGroup>,
    pub by_plugin: Vec<RecordGroup>,
}

fn filter_where(filter: &RecordFilter, prefix: &str) -> (String, Vec<Value>) {
    let mut sql = String::from("1 = 1");
    let mut args: Vec<Value> = Vec::new();
    if let Some(model) = &filter.model {
        sql.push_str(&format!(" AND {prefix}model = ?"));
        args.push(Value::Text(model.clone()));
    }
    if let Some(alias) = &filter.alias {
        sql.push_str(&format!(" AND {prefix}model = ?"));
        args.push(Value::Text(alias.clone()));
    }
    if let Some(plugin) = &filter.plugin {
        sql.push_str(&format!(
            " AND EXISTS (SELECT 1 FROM request_attempts a WHERE a.request_id = {prefix}id AND a.plugin_id = ?)"
        ));
        args.push(Value::Text(plugin.clone()));
    }
    if let Some(kind) = filter.kind {
        sql.push_str(&format!(" AND {prefix}kind = ?"));
        args.push(Value::Text(kind.as_str().to_string()));
    }
    if let Some(status) = filter.status {
        sql.push_str(&format!(" AND {prefix}status = ?"));
        args.push(Value::Text(status.as_str().to_string()));
    }
    (sql, args)
}

impl Db {
    /// Inserts a request and its attempts in one transaction.
    pub fn insert_request(&self, request: &RequestRow, attempts: &[AttemptRow]) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO requests (id, started_at, finished_at, kind, wire_format, model, status, http_status, latency_ms, tokens_in, tokens_out, cached_tokens_in, cost_usd, error_code, error_message, attempts, tool_rounds, prompt_tokens_router, prompt_tokens_merged_tools, prompt_tokens_client, media_output)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21)",
            params![
                &request.id,
                request.started_at,
                request.finished_at,
                request.kind.as_str(),
                request.wire_format.as_str(),
                request.model.as_deref(),
                request.status.as_str(),
                request.http_status,
                request.latency_ms,
                request.tokens_in,
                request.tokens_out,
                request.cached_tokens_in,
                request.cost_usd,
                request.error_code.as_deref(),
                request.error_message.as_deref(),
                request.attempts,
                request.tool_rounds,
                request.prompt_tokens_router,
                request.prompt_tokens_merged_tools,
                request.prompt_tokens_client,
                request
                    .media_output
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()?,
            ],
        )?;
        insert_attempt_rows(&tx, attempts)?;
        crate::analytics::upsert_request_rollup(&tx, request)?;
        crate::analytics::upsert_attempts_rollup(&tx, request.kind.as_str(), attempts)?;
        tx.commit()?;
        Ok(())
    }

    /// Inserts nested `call-plugin` attempt rows for an existing request (the same
    /// `request_id` parent link, D148). Fails when the request row does not exist yet
    /// (foreign key).
    pub fn insert_attempts(&self, attempts: &[AttemptRow]) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        insert_attempt_rows(&tx, attempts)?;
        add_attempt_rollups(&tx, attempts)?;
        tx.commit()?;
        Ok(())
    }

    pub fn get_record(&self, id: &str) -> Result<Option<RequestRow>> {
        let conn = self.lock();
        let sql = format!("SELECT {} FROM requests WHERE id = ?1", RequestRow::COLUMNS);
        Ok(conn
            .query_row(&sql, params![id], RequestRow::from_row)
            .optional_or_none()?)
    }

    /// The first non-null `entry` per request id among `request_ids`, in one query (L-4):
    /// replaces the per-row `list_attempts` N+1 in `admin_records_list`.
    pub fn first_attempt_entries(
        &self,
        request_ids: &[String],
    ) -> Result<std::collections::HashMap<String, String>> {
        let mut out = std::collections::HashMap::new();
        if request_ids.is_empty() {
            return Ok(out);
        }
        let conn = self.lock();
        let placeholders = vec!["?"; request_ids.len()].join(",");
        let sql = format!(
            "SELECT request_id, entry FROM request_attempts WHERE request_id IN ({placeholders}) AND entry IS NOT NULL ORDER BY request_id ASC, attempt_index ASC"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(request_ids.iter()), |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (request_id, entry) = row?;
            out.entry(request_id).or_insert(entry);
        }
        Ok(out)
    }

    /// Attempts of a request, ordered by `attempt_index` ascending (D109).
    pub fn list_attempts(&self, request_id: &str) -> Result<Vec<AttemptRow>> {
        let conn = self.lock();
        let sql = format!(
            "SELECT {} FROM request_attempts WHERE request_id = ?1 ORDER BY attempt_index ASC",
            AttemptRow::COLUMNS
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![request_id], AttemptRow::from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Lists request records ordered `started_at DESC, id DESC`, exclusive cursor under
    /// that order (D105).
    pub fn list_records(&self, filter: &RecordFilter) -> Result<Vec<RequestRow>> {
        let (mut where_sql, mut args) = filter_where(filter, "requests.");
        if let Some((started_at, id)) = &filter.before {
            where_sql.push_str(" AND (started_at < ? OR (started_at = ? AND id < ?))");
            args.push(Value::Integer(*started_at));
            args.push(Value::Integer(*started_at));
            args.push(Value::Text(id.clone()));
        }
        let sql = format!(
            "SELECT {} FROM requests WHERE {where_sql} ORDER BY started_at DESC, id DESC LIMIT ?",
            RequestRow::COLUMNS
        );
        args.push(Value::Integer(filter.limit.clamp(1, 10_000)));
        let conn = self.lock();
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(args), RequestRow::from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Filter-wide totals and grouped counts (`by_model`, `by_alias`, `by_plugin`),
    /// ignoring `limit` and `before` (D141).
    pub fn record_counts(&self, filter: &RecordFilter) -> Result<RecordCounts> {
        let (where_sql, args) = filter_where(filter, "requests.");
        let conn = self.lock();
        let (requests, tokens_in, tokens_out, cached_tokens_in, cost_usd): (i64, i64, i64, i64, f64) =
            conn.query_row(
                &format!(
                    "SELECT COUNT(*), COALESCE(SUM(tokens_in), 0), COALESCE(SUM(tokens_out), 0), COALESCE(SUM(cached_tokens_in), 0), COALESCE(SUM(cost_usd), 0.0) FROM requests WHERE {where_sql}"
                ),
                rusqlite::params_from_iter(args.clone()),
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
            )?;
        let by_model = conn
            .prepare(&format!(
                "SELECT model, COUNT(*), COALESCE(SUM(cost_usd), 0.0) FROM requests WHERE {where_sql} GROUP BY model ORDER BY model ASC"
            ))?
            .query_map(rusqlite::params_from_iter(args.clone()), |row| {
                Ok(RecordGroup {
                    key: row.get(0)?,
                    requests: row.get(1)?,
                    cost_usd: row.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let (alias_where, alias_args) = filter_where(filter, "r.");
        let by_alias = conn
            .prepare(&format!(
                "SELECT r.model, COUNT(*), COALESCE(SUM(r.cost_usd), 0.0) FROM requests r JOIN aliases a ON a.alias = r.model WHERE {alias_where} GROUP BY r.model ORDER BY r.model ASC"
            ))?
            .query_map(rusqlite::params_from_iter(alias_args), |row| {
                Ok(RecordGroup {
                    key: row.get(0)?,
                    requests: row.get(1)?,
                    cost_usd: row.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let by_plugin = conn
            .prepare(&format!(
                "SELECT a.plugin_id, COUNT(DISTINCT a.request_id), COALESCE(SUM(a.cost_usd), 0.0) FROM request_attempts a WHERE a.plugin_id IS NOT NULL AND a.request_id IN (SELECT id FROM requests WHERE {where_sql}) GROUP BY a.plugin_id ORDER BY a.plugin_id ASC"
            ))?
            .query_map(rusqlite::params_from_iter(args), |row| {
                Ok(RecordGroup {
                    key: row.get(0)?,
                    requests: row.get(1)?,
                    cost_usd: row.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(RecordCounts {
            requests,
            tokens_in,
            tokens_out,
            cached_tokens_in,
            cost_usd,
            by_model,
            by_alias,
            by_plugin,
        })
    }

    /// Sum of `requests.cost_usd` for records with `started_at >= since_ms` (budget check,
    /// D141); `0.0` when none.
    pub fn spent_since(&self, since_ms: i64) -> Result<f64> {
        let conn = self.lock();
        Ok(conn.query_row(
            "SELECT COALESCE(SUM(cost_usd), 0.0) FROM requests WHERE started_at >= ?1",
            params![since_ms],
            |row| row.get(0),
        )?)
    }

    /// Deletes requests with `started_at < cutoff_ms`; attempts cascade. Returns the number
    /// of requests removed (D68 retention). Analytics rollups are not cascaded (D251).
    pub fn prune_records_before(&self, cutoff_ms: i64) -> Result<usize> {
        let conn = self.lock();
        Ok(conn.execute(
            "DELETE FROM requests WHERE started_at < ?1",
            params![cutoff_ms],
        )?)
    }

    /// Deletes hourly rollup rows whose hour key is before `cutoff_hour`
    /// (`YYYY-MM-DDTHH:00Z`); returns the total rows removed from both rollup tables
    /// (D251 analytics retention).
    pub fn prune_rollups_before(&self, cutoff_hour: &str) -> Result<usize> {
        let conn = self.lock();
        let requests = conn.execute(
            "DELETE FROM analytics_requests_hourly WHERE hour < ?1",
            params![cutoff_hour],
        )?;
        let attempts = conn.execute(
            "DELETE FROM analytics_attempts_hourly WHERE hour < ?1",
            params![cutoff_hour],
        )?;
        Ok(requests + attempts)
    }

    /// Deletes one request; attempts cascade.
    pub fn delete_request(&self, id: &str) -> Result<bool> {
        let conn = self.lock();
        Ok(conn.execute("DELETE FROM requests WHERE id = ?1", params![id])? > 0)
    }
}

fn add_attempt_rollups(conn: &rusqlite::Connection, attempts: &[AttemptRow]) -> Result<()> {
    let mut grouped: std::collections::BTreeMap<String, Vec<AttemptRow>> =
        std::collections::BTreeMap::new();
    for attempt in attempts {
        grouped
            .entry(attempt.request_id.clone())
            .or_default()
            .push(attempt.clone());
    }
    for (request_id, rows) in grouped {
        let request_kind: String = conn.query_row(
            "SELECT kind FROM requests WHERE id = ?1",
            params![request_id],
            |row| row.get(0),
        )?;
        crate::analytics::upsert_attempts_rollup(conn, &request_kind, &rows)?;
    }
    Ok(())
}

fn insert_attempt_rows(conn: &rusqlite::Connection, attempts: &[AttemptRow]) -> Result<()> {
    for attempt in attempts {
        let usage = attempt
            .usage
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        conn.execute(
            "INSERT INTO request_attempts (id, request_id, attempt_index, kind, plugin_id, provider_model, entry, status, http_status, latency_ms, tokens_in, tokens_out, cached_tokens_in, cost_usd, usage, error_code, error_message, started_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)",
            params![
                &attempt.id,
                &attempt.request_id,
                attempt.attempt_index,
                attempt.kind.as_str(),
                attempt.plugin_id.as_deref(),
                attempt.provider_model.as_deref(),
                attempt.entry.as_deref(),
                attempt.status.as_str(),
                attempt.http_status,
                attempt.latency_ms,
                attempt.tokens_in,
                attempt.tokens_out,
                attempt.cached_tokens_in,
                attempt.cost_usd,
                usage,
                attempt.error_code.as_deref(),
                attempt.error_message.as_deref(),
                attempt.started_at,
            ],
        )?;
    }
    Ok(())
}

trait OptionalRow<T> {
    fn optional_or_none(self) -> rusqlite::Result<Option<T>>;
}

impl<T> OptionalRow<T> for rusqlite::Result<T> {
    fn optional_or_none(self) -> rusqlite::Result<Option<T>> {
        match self {
            Ok(value) => Ok(Some(value)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(error) => Err(error),
        }
    }
}

/// Cheap aggregate counters for `GET /metrics` (D136): no secrets, one read transaction.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RequestMetrics {
    pub total: i64,
    pub errors: i64,
    pub cost_usd: f64,
    pub by_kind: Vec<(String, i64)>,
    pub by_status: Vec<(String, i64)>,
    pub plugins: i64,
    pub entries: i64,
}

impl Db {
    /// Aggregate request/plugin/entry counters over the store (D136).
    pub fn request_metrics(&self) -> Result<RequestMetrics> {
        let conn = self.lock();
        let (total, cost_usd): (i64, f64) = conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(cost_usd), 0.0) FROM requests",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let errors: i64 = conn.query_row(
            "SELECT COUNT(*) FROM requests WHERE status != 'ok'",
            [],
            |row| row.get(0),
        )?;
        let by_kind = group_counts(
            &conn,
            "SELECT kind, COUNT(*) FROM requests GROUP BY kind ORDER BY kind",
        )?;
        let by_status = group_counts(
            &conn,
            "SELECT status, COUNT(*) FROM requests GROUP BY status ORDER BY status",
        )?;
        let plugins: i64 = conn.query_row("SELECT COUNT(*) FROM plugins", [], |row| row.get(0))?;
        let entries: i64 = conn.query_row("SELECT COUNT(*) FROM entries", [], |row| row.get(0))?;
        Ok(RequestMetrics {
            total,
            errors,
            cost_usd,
            by_kind,
            by_status,
            plugins,
            entries,
        })
    }
}

fn group_counts(conn: &rusqlite::Connection, sql: &str) -> Result<Vec<(String, i64)>> {
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}
