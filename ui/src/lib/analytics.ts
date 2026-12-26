import { formatCount, formatMs, formatTokens, formatUsd } from './format';
import type {
  AnalyticsBucket,
  AnalyticsMetrics,
  AnalyticsOrderBy,
  AnalyticsQuery,
  AnalyticsRange,
  AnalyticsResponse,
  AnalyticsRow,
  AnalyticsSource,
} from './types';

export const ANALYTICS_KINDS = ['chat', 'realtime', 'decision', 'audio_tts', 'audio_stt', 'embedding', 'image', 'mcp_tool'];
export const ANALYTICS_STATUSES = ['ok', 'error', 'cancelled'];
export const ANALYTICS_RANGES: AnalyticsRange[] = ['24h', '7d', '30d', '90d', 'all'];
export const DEFAULT_RANGE: AnalyticsRange = '7d';

export const GROUP_OPTIONS: Record<AnalyticsSource, { group: string; label: string }[]> = {
  requests: [
    { group: 'model', label: 'Model' },
    { group: 'kind', label: 'Kind' },
    { group: 'status', label: 'Status' },
    { group: 'wire_format', label: 'Wire format' },
    { group: 'error_code', label: 'Error code' },
  ],
  attempts: [
    { group: 'plugin_id', label: 'Plugin' },
    { group: 'provider_model', label: 'Provider model' },
    { group: 'entry', label: 'Entry' },
    { group: 'kind', label: 'Kind' },
    { group: 'status', label: 'Status' },
    { group: 'error_code', label: 'Error code' },
    { group: 'request_kind', label: 'Request kind' },
  ],
};

export const ORDER_OPTIONS: { value: AnalyticsOrderBy; label: string }[] = [
  { value: 'bucket_start', label: 'Bucket start' },
  { value: 'requests', label: 'Requests' },
  { value: 'errors', label: 'Errors' },
  { value: 'error_rate', label: 'Error rate' },
  { value: 'tokens_in', label: 'Tokens in' },
  { value: 'tokens_out', label: 'Tokens out' },
  { value: 'cached_tokens_in', label: 'Cached tokens in' },
  { value: 'cost_usd', label: 'Cost' },
  { value: 'latency_ms_avg', label: 'Latency avg' },
  { value: 'latency_ms_max', label: 'Latency max' },
];

export type ChartMetric = 'requests' | 'errors' | 'cost_usd' | 'tokens' | 'latency_ms_avg';

export interface AnalyticsState {
  source: AnalyticsSource;
  range: AnalyticsRange;
  bucket: AnalyticsBucket;
  groupBy: string;
  orderBy: AnalyticsOrderBy;
  order: 'asc' | 'desc';
  limit: number;
  kind: string;
  status: string;
  /** Applied model filter (requests source only). */
  model: string;
  /** Applied plugin filter (attempts source only). */
  pluginId: string;
}

export interface AnalyticsFilterState {
  source: AnalyticsSource;
  groupBy: string;
  model: string;
  pluginId: string;
}

/** A group_by value is only valid for the matching source; empty means "no grouping". */
export function clampGroupBy(source: AnalyticsSource, groupBy: string): string {
  if (!groupBy) return '';
  const valid = GROUP_OPTIONS[source].some((option) => option.group === groupBy);
  return valid ? groupBy : (GROUP_OPTIONS[source][0]?.group ?? '');
}

/** Switching source clamps group_by immediately and drops source-specific filters. */
export function switchAnalyticsSource(state: AnalyticsFilterState, next: AnalyticsSource): AnalyticsFilterState {
  return {
    source: next,
    groupBy: clampGroupBy(next, state.groupBy),
    model: '',
    pluginId: '',
  };
}

/**
 * Builds the single valid query for the current state. group_by is clamped to the chosen
 * source and source-specific filters are only emitted on their own source, so a switch can
 * never send the previous source's group_by (400).
 */
export function buildAnalyticsQuery(state: AnalyticsState): AnalyticsQuery {
  const src = state.source;
  const b = state.bucket;
  const groupBy = clampGroupBy(src, state.groupBy);
  const q: AnalyticsQuery = {
    source: src,
    range: state.range,
    bucket: b,
    limit: state.limit,
  };
  if (groupBy) q.group_by = groupBy;
  if (b !== 'none' || state.orderBy !== 'bucket_start') {
    q.order_by = state.orderBy;
    q.order = state.order;
  }
  if (src === 'requests' && state.model.trim()) q.model = state.model.trim();
  if (src === 'attempts' && state.pluginId.trim()) q.plugin_id = state.pluginId.trim();
  if (state.kind) q.kind = state.kind;
  if (state.status) q.status = state.status;
  if (src === 'requests') q.percentiles = 'p50,p95';
  return q;
}

export function analyticsParams(query: AnalyticsQuery): Record<string, string | number | undefined> {
  return {
    source: query.source,
    range: query.range,
    from: query.from as string | number | undefined,
    to: query.to as string | number | undefined,
    bucket: query.bucket,
    group_by: query.group_by,
    order_by: query.order_by,
    order: query.order,
    limit: query.limit,
    percentiles: query.percentiles,
    model: query.model,
    kind: query.kind,
    request_kind: query.request_kind,
    status: query.status,
    wire_format: query.wire_format,
    error_code: query.error_code,
    plugin_id: query.plugin_id,
    provider_model: query.provider_model,
    entry: query.entry,
  };
}

/** Query-string params for the JSON/CSV analytics endpoints (empties omitted, format=csv). */
export function analyticsSearchParams(query: AnalyticsQuery, format?: 'csv'): URLSearchParams {
  const params = new URLSearchParams();
  for (const [key, value] of Object.entries(analyticsParams(query))) {
    if (value !== undefined && value !== null && value !== '') params.set(key, String(value));
  }
  if (format === 'csv') params.set('format', 'csv');
  return params;
}

const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

export function bucketLabel(iso: string | undefined, bucket: AnalyticsBucket): string {
  if (!iso) return '';
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  const pad = (n: number) => String(n).padStart(2, '0');
  if (bucket === 'hour') return `${MONTHS[date.getMonth()]} ${date.getDate()} ${pad(date.getHours())}:00`;
  if (bucket === 'month') return `${MONTHS[date.getMonth()]} ${date.getFullYear()}`;
  return `${MONTHS[date.getMonth()]} ${date.getDate()}`;
}

const DIM_LABELS: Record<string, string> = {
  model: 'Model',
  kind: 'Kind',
  status: 'Status',
  wire_format: 'Wire format',
  error_code: 'Error code',
  plugin_id: 'Plugin',
  provider_model: 'Provider model',
  entry: 'Entry',
  request_kind: 'Request kind',
};

export function dimLabel(dim: string): string {
  return DIM_LABELS[dim] ?? dim;
}

export function metricValue(row: AnalyticsRow, metric: ChartMetric): number {
  switch (metric) {
    case 'tokens':
      return (row.tokens_in ?? 0) + (row.tokens_out ?? 0);
    case 'latency_ms_avg':
      return row.latency_ms_avg ?? 0;
    default:
      return Number(row[metric] ?? 0) || 0;
  }
}

export function formatMetricValue(value: number, metric: ChartMetric): string {
  if (metric === 'cost_usd') return formatUsd(value);
  if (metric === 'latency_ms_avg') return formatMs(value);
  return formatTokens(value);
}

export interface AnalyticsChart {
  labels: string[];
  series: { key: string; label?: string; values: number[] }[];
}

const EMPTY_CHART: AnalyticsChart = { labels: [], series: [] };

function dimKey(row: AnalyticsRow, dims: string[]): string {
  return dims.map((dim) => String(row[dim] ?? '(none)')).join(' / ');
}

/** Bucket-aligned label/series builder for the Analytics chart (top 5 groups + Others). */
export function buildAnalyticsChart(
  response: AnalyticsResponse | undefined,
  metric: ChartMetric,
  fallbackBucket: AnalyticsBucket,
): AnalyticsChart {
  if (!response) return EMPTY_CHART;
  const responseBucket = response.bucket ?? fallbackBucket;
  const dims = response.group_by ?? [];
  const allRows = response.rows ?? [];
  if (responseBucket === 'none') {
    if (dims.length === 0) {
      const total =
        metric === 'tokens'
          ? (response.totals.tokens_in ?? 0) + (response.totals.tokens_out ?? 0)
          : metricValue({ ...(response.totals as AnalyticsMetrics) } as AnalyticsRow, metric);
      if (!total) return EMPTY_CHART;
      return { labels: ['Total'], series: [{ key: metric, label: metric, values: [total] }] };
    }
    if (allRows.length === 0) return EMPTY_CHART;
    const sums = new Map<string, number>();
    for (const row of allRows) {
      const key = dimKey(row, dims);
      sums.set(key, (sums.get(key) ?? 0) + metricValue(row, metric));
    }
    const top = [...sums.entries()].sort((a, b) => b[1] - a[1]).slice(0, 8);
    return {
      labels: top.map(([key]) => key),
      series: [{ key: metric, label: metric, values: top.map(([, value]) => value) }],
    };
  }
  if (allRows.length === 0) return EMPTY_CHART;
  const bucketStarts = [...new Set(allRows.map((row) => String(row.bucket_start ?? '')))]
    .filter(Boolean)
    .sort();
  const labels = bucketStarts.map((iso) => bucketLabel(iso, responseBucket));
  if (dims.length === 0) {
    const byBucket = new Map<string, number>();
    for (const row of allRows) {
      const key = String(row.bucket_start ?? '');
      byBucket.set(key, (byBucket.get(key) ?? 0) + metricValue(row, metric));
    }
    return {
      labels,
      series: [{ key: metric, label: metric, values: bucketStarts.map((iso) => byBucket.get(iso) ?? 0) }],
    };
  }
  const groupSums = new Map<string, number>();
  for (const row of allRows) {
    const key = dimKey(row, dims);
    groupSums.set(key, (groupSums.get(key) ?? 0) + metricValue(row, metric));
  }
  const ranked = [...groupSums.entries()].sort((a, b) => b[1] - a[1]).map(([key]) => key);
  const same = [...new Set(ranked.slice(0, 5))];
  const hasOthers = ranked.length > 5;
  const keys = hasOthers ? [...same, '__others__'] : same;
  const byKey = new Map<string, Map<string, number>>();
  for (const key of keys) byKey.set(key, new Map());
  for (const row of allRows) {
    const groupKey = dimKey(row, dims);
    const target = same.includes(groupKey) ? groupKey : '__others__';
    const bucketKey = String(row.bucket_start ?? '');
    const map = byKey.get(target);
    if (!map) continue;
    map.set(bucketKey, (map.get(bucketKey) ?? 0) + metricValue(row, metric));
  }
  return {
    labels,
    series: keys.map((key) => ({
      key,
      label: key === '__others__' ? 'Others' : key,
      values: bucketStarts.map((iso) => byKey.get(key)?.get(iso) ?? 0),
    })),
  };
}

export function requestsHint(source: AnalyticsSource, totals: AnalyticsMetrics | null): string {
  if (source === 'attempts') return `${totals?.attempts ?? 0} attempts · distinct requests`;
  return formatCount(totals?.errors ?? 0, 'error');
}

export function costHint(source: AnalyticsSource): string {
  return source === 'attempts'
    ? 'USD · sum of attempts cost over the filtered range'
    : 'USD · sum of request cost over the filtered range';
}

export function errorRateHint(totals: AnalyticsMetrics | null): string {
  return formatCount(totals?.errors ?? 0, 'error');
}

/** Latency KPI hint: no misleading 0 ms percentiles when nothing timed exists. */
export function latencyHint(totals: AnalyticsMetrics | null): string {
  if (!totals || totals.requests === 0 || (totals.latency_ms_avg == null && totals.latency_ms_max == null)) {
    return 'no timed requests yet';
  }
  const parts: string[] = [];
  if (totals.latency_ms_max != null) parts.push(`max ${formatMs(totals.latency_ms_max)}`);
  if (totals.latency_ms_p50 !== undefined) parts.push(`p50 ${formatMs(totals.latency_ms_p50)}`);
  if (totals.latency_ms_p95 !== undefined) parts.push(`p95 ${formatMs(totals.latency_ms_p95)}`);
  return parts.length > 0 ? parts.join(' · ') : 'no timed requests yet';
}

export interface LatencySummary {
  count: number;
  avg: number | null;
  max: number | null;
}

/** Overview KPI helper: average/max latency over loaded records, null when empty. */
export function latencySummary(records: readonly { latency_ms?: number | null }[]): LatencySummary {
  const values = records
    .map((record) => record.latency_ms)
    .filter((value): value is number => typeof value === 'number' && Number.isFinite(value));
  if (values.length === 0) return { count: 0, avg: null, max: null };
  const sum = values.reduce((acc, value) => acc + value, 0);
  return {
    count: values.length,
    avg: sum / values.length,
    max: Math.max(...values),
  };
}

export function overviewLatencyHint(summary: LatencySummary): string {
  if (summary.count === 0 || summary.max == null) return 'no timed requests yet';
  return `max ${formatMs(summary.max)} · ${formatCount(summary.count, 'timed request')}`;
}
