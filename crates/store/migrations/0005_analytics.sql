-- 0005_analytics.sql (D251): hourly usage rollups, maintained in the insert_request transaction
CREATE TABLE analytics_requests_hourly (
  hour              TEXT    NOT NULL,             -- 'YYYY-MM-DDTHH:00Z' (UTC hour)
  model             TEXT    NOT NULL,             -- COALESCE(requests.model, '')
  kind              TEXT    NOT NULL,
  wire_format       TEXT    NOT NULL,
  status            TEXT    NOT NULL,
  error_code        TEXT    NOT NULL,             -- COALESCE(error_code, '')
  requests          INTEGER NOT NULL,
  errors            INTEGER NOT NULL,             -- status != 'ok'
  tokens_in         INTEGER NOT NULL,
  tokens_out        INTEGER NOT NULL,
  cached_tokens_in  INTEGER NOT NULL,
  cost_nanos        INTEGER NOT NULL,             -- ROUND(cost_usd * 1e9)
  latency_ms_sum    INTEGER NOT NULL,
  latency_ms_max    INTEGER NOT NULL,
  attempts_sum      INTEGER NOT NULL,
  tool_rounds_sum   INTEGER NOT NULL,
  PRIMARY KEY (hour, model, kind, wire_format, status, error_code)
) WITHOUT ROWID, STRICT;

CREATE TABLE analytics_attempts_hourly (
  hour             TEXT    NOT NULL,
  kind             TEXT    NOT NULL,             -- model | tool | media
  plugin_id        TEXT    NOT NULL,             -- '' when NULL
  provider_model   TEXT    NOT NULL,
  entry            TEXT    NOT NULL,
  status           TEXT    NOT NULL,
  error_code       TEXT    NOT NULL,
  request_kind     TEXT    NOT NULL,             -- owning requests.kind
  attempts         INTEGER NOT NULL,
  requests         INTEGER NOT NULL,             -- once per (hour, dims) per request
  tokens_in        INTEGER NOT NULL,
  tokens_out       INTEGER NOT NULL,
  cached_tokens_in INTEGER NOT NULL,
  cost_nanos       INTEGER NOT NULL,
  latency_ms_sum   INTEGER NOT NULL,
  latency_ms_max   INTEGER NOT NULL,
  PRIMARY KEY (hour, kind, plugin_id, provider_model, entry, status, error_code, request_kind)
) WITHOUT ROWID, STRICT;

DROP INDEX IF EXISTS requests_model;
CREATE INDEX requests_analytics_model ON requests(
  model, started_at, status, kind, cost_usd, tokens_in, tokens_out, cached_tokens_in);
CREATE INDEX request_attempts_analytics_provider ON request_attempts(
  kind, plugin_id, started_at, provider_model, entry, cost_usd, tokens_in, tokens_out,
  cached_tokens_in, status, request_id);

-- one-time backfill of existing rows
INSERT INTO analytics_requests_hourly
  (hour, model, kind, wire_format, status, error_code, requests, errors,
   tokens_in, tokens_out, cached_tokens_in, cost_nanos, latency_ms_sum,
   latency_ms_max, attempts_sum, tool_rounds_sum)
SELECT strftime('%Y-%m-%dT%H:00Z', started_at / 1000, 'unixepoch'),
       COALESCE(model, ''), kind, wire_format, status, COALESCE(error_code, ''),
       COUNT(*), COALESCE(SUM(status != 'ok'), 0),
       COALESCE(SUM(tokens_in), 0), COALESCE(SUM(tokens_out), 0),
       COALESCE(SUM(cached_tokens_in), 0),
       COALESCE(SUM(CAST(ROUND(cost_usd * 1e9) AS INTEGER)), 0),
       COALESCE(SUM(latency_ms), 0), COALESCE(MAX(latency_ms), 0),
       COALESCE(SUM(attempts), 0), COALESCE(SUM(tool_rounds), 0)
FROM requests
GROUP BY 1, 2, 3, 4, 5, 6;

INSERT INTO analytics_attempts_hourly
  (hour, kind, plugin_id, provider_model, entry, status, error_code, request_kind,
   attempts, requests, tokens_in, tokens_out, cached_tokens_in, cost_nanos,
   latency_ms_sum, latency_ms_max)
SELECT strftime('%Y-%m-%dT%H:00Z', a.started_at / 1000, 'unixepoch'),
       a.kind, COALESCE(a.plugin_id, ''), COALESCE(a.provider_model, ''),
       COALESCE(a.entry, ''), a.status, COALESCE(a.error_code, ''), r.kind,
       COUNT(*), COUNT(DISTINCT a.request_id),
       COALESCE(SUM(a.tokens_in), 0), COALESCE(SUM(a.tokens_out), 0),
       COALESCE(SUM(a.cached_tokens_in), 0),
       COALESCE(SUM(CAST(ROUND(a.cost_usd * 1e9) AS INTEGER)), 0),
       COALESCE(SUM(a.latency_ms), 0), COALESCE(MAX(a.latency_ms), 0)
FROM request_attempts a
JOIN requests r ON r.id = a.request_id
GROUP BY 1, 2, 3, 4, 5, 6, 7, 8;

ANALYZE;
