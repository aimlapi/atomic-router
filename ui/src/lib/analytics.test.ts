import { describe, expect, it } from 'vitest';
import {
  analyticsParams,
  analyticsSearchParams,
  bucketLabel,
  buildAnalyticsChart,
  buildAnalyticsQuery,
  clampGroupBy,
  costHint,
  dimLabel,
  errorRateHint,
  formatMetricValue,
  latencyHint,
  latencySummary,
  metricValue,
  overviewLatencyHint,
  requestsHint,
  switchAnalyticsSource,
  type AnalyticsState,
} from './analytics';
import type { AnalyticsMetrics, AnalyticsResponse, AnalyticsRow } from './types';

const metrics = (overrides: Partial<AnalyticsMetrics> = {}): AnalyticsMetrics => ({
  requests: 0,
  errors: 0,
  error_rate: 0,
  tokens_in: 0,
  tokens_out: 0,
  cached_tokens_in: 0,
  cost_usd: 0,
  latency_ms_avg: null,
  latency_ms_max: null,
  ...overrides,
});

function state(overrides: Partial<AnalyticsState> = {}): AnalyticsState {
  return {
    source: 'requests',
    range: '7d',
    bucket: 'day',
    groupBy: 'model',
    orderBy: 'bucket_start',
    order: 'asc',
    limit: 100,
    kind: '',
    status: '',
    model: '',
    pluginId: '',
    ...overrides,
  };
}

function response(overrides: Partial<AnalyticsResponse> = {}): AnalyticsResponse {
  return {
    source: 'requests',
    from: '2026-12-19T00:00:00.000Z',
    to: '2026-12-26T00:00:00.000Z',
    from_ms: 0,
    to_ms: 0,
    bucket: 'day',
    group_by: [],
    currency: 'USD',
    totals: metrics(),
    rows: [],
    row_count: 0,
    truncated: false,
    generated_at: '2026-12-26T00:00:00.000Z',
    ...overrides,
  };
}

const row = (overrides: Partial<AnalyticsRow> = {}): AnalyticsRow => ({
  ...metrics(),
  ...overrides,
});

describe('source switch and group_by clamping', () => {
  it('clamps group_by to the source and keeps "no grouping"', () => {
    expect(clampGroupBy('attempts', 'model')).toBe('plugin_id');
    expect(clampGroupBy('requests', 'plugin_id')).toBe('model');
    expect(clampGroupBy('attempts', 'entry')).toBe('entry');
    expect(clampGroupBy('requests', 'kind')).toBe('kind');
    expect(clampGroupBy('requests', '')).toBe('');
    expect(clampGroupBy('attempts', '')).toBe('');
  });

  it('switchAnalyticsSource resets invalid group_by and source-specific filters in one step', () => {
    const switched = switchAnalyticsSource(
      { source: 'requests', groupBy: 'model', model: 'deepseek/deepseek-v4.1-flash', pluginId: 'p' },
      'attempts',
    );
    expect(switched).toEqual({ source: 'attempts', groupBy: 'plugin_id', model: '', pluginId: '' });
    // A group valid on both sources is preserved.
    const same = switchAnalyticsSource(
      { source: 'requests', groupBy: 'status', model: 'm', pluginId: '' },
      'attempts',
    );
    expect(same.groupBy).toBe('status');
    // No grouping stays no grouping.
    expect(
      switchAnalyticsSource({ source: 'attempts', groupBy: '', model: '', pluginId: 'p' }, 'requests').groupBy,
    ).toBe('');
  });
});

describe('analytics query builder', () => {
  it('builds one valid requests query and never emits the other source group_by', () => {
    const q = buildAnalyticsQuery(
      state({ source: 'requests', groupBy: 'plugin_id', model: '  deepseek-chat  ', pluginId: 'ignored' }),
    );
    expect(q.source).toBe('requests');
    expect(q.group_by).toBe('model');
    expect(q.model).toBe('deepseek-chat');
    expect(q.plugin_id).toBeUndefined();
    expect(q.percentiles).toBe('p50,p95');
    expect(q.range).toBe('7d');
    expect(q.bucket).toBe('day');
    expect(q.order_by).toBe('bucket_start');
    expect(q.order).toBe('asc');
  });

  it('builds one valid attempts query with plugin_id and no percentiles/model', () => {
    const q = buildAnalyticsQuery(
      state({ source: 'attempts', groupBy: 'model', model: 'ignored', pluginId: 'local:jobs', kind: 'chat' }),
    );
    expect(q.group_by).toBe('plugin_id');
    expect(q.plugin_id).toBe('local:jobs');
    expect(q.model).toBeUndefined();
    expect(q.percentiles).toBeUndefined();
    expect(q.kind).toBe('chat');
  });

  it('emits order for grouped/none buckets and omits empty group_by', () => {
    const ordered = buildAnalyticsQuery(
      state({ bucket: 'none', groupBy: '', orderBy: 'cost_usd', order: 'desc' }),
    );
    expect(ordered.group_by).toBeUndefined();
    expect(ordered.order_by).toBe('cost_usd');
    expect(ordered.order).toBe('desc');
    const plain = buildAnalyticsQuery(state({ bucket: 'none', groupBy: '', orderBy: 'bucket_start' }));
    expect(plain.order_by).toBeUndefined();
    expect(plain.group_by).toBeUndefined();
  });

  it('serialises params, skips empties and preserves filters in the CSV link', () => {
    const q = buildAnalyticsQuery(
      state({ source: 'attempts', groupBy: 'entry', pluginId: 'local:jobs', status: 'error', limit: 50 }),
    );
    const json = analyticsSearchParams(q);
    expect(json.get('source')).toBe('attempts');
    expect(json.get('group_by')).toBe('entry');
    expect(json.get('plugin_id')).toBe('local:jobs');
    expect(json.get('status')).toBe('error');
    expect(json.get('limit')).toBe('50');
    expect(json.has('model')).toBe(false);
    expect(json.has('format')).toBe(false);
    const csv = analyticsSearchParams(q, 'csv');
    expect(csv.get('format')).toBe('csv');
    expect(csv.get('group_by')).toBe('entry');
    expect(csv.get('plugin_id')).toBe('local:jobs');
    expect(analyticsParams(q).percentiles).toBeUndefined();
  });

  it('maps order_by/order for sort keys', () => {
    const q = analyticsSearchParams(
      buildAnalyticsQuery(state({ orderBy: 'latency_ms_avg', order: 'asc', bucket: 'none' })),
    );
    expect(q.get('order_by')).toBe('latency_ms_avg');
    expect(q.get('order')).toBe('asc');
  });
});

describe('analytics labels and metric helpers', () => {
  it('formats bucket labels for hour/day/month and handles invalid input', () => {
    const iso = '2026-12-26T14:00:00.000Z';
    expect(bucketLabel(iso, 'hour')).toMatch(/^Dec 26 \d\d:00$/);
    expect(bucketLabel(iso, 'day')).toBe('Dec 26');
    expect(bucketLabel(iso, 'week')).toBe('Dec 26');
    expect(bucketLabel(iso, 'month')).toBe('Dec 2026');
    expect(bucketLabel(undefined, 'day')).toBe('');
    expect(bucketLabel('not-a-date', 'day')).toBe('not-a-date');
    expect(dimLabel('plugin_id')).toBe('Plugin');
    expect(dimLabel('custom_dim')).toBe('custom_dim');
  });

  it('reads metric values and formats them', () => {
    const r = row({ requests: 5, cost_usd: 0.000123, tokens_in: 100, tokens_out: 20, latency_ms_avg: 906 });
    expect(metricValue(r, 'requests')).toBe(5);
    expect(metricValue(r, 'tokens')).toBe(120);
    expect(metricValue(r, 'latency_ms_avg')).toBe(906);
    expect(metricValue(row({ latency_ms_avg: null }), 'latency_ms_avg')).toBe(0);
    expect(formatMetricValue(0.000123, 'cost_usd')).toBe('$0.000123');
    expect(formatMetricValue(906, 'latency_ms_avg')).toBe('906 ms');
    expect(formatMetricValue(12345, 'tokens')).toBe('12.3k');
  });
});

describe('analytics chart builder', () => {
  it('returns an empty chart for empty rows and undefined responses', () => {
    expect(buildAnalyticsChart(undefined, 'requests', 'day')).toEqual({ labels: [], series: [] });
    expect(buildAnalyticsChart(response({ rows: [], group_by: ['model'] }), 'requests', 'day')).toEqual({
      labels: [],
      series: [],
    });
    expect(buildAnalyticsChart(response({ bucket: 'none' }), 'requests', 'none')).toEqual({
      labels: [],
      series: [],
    });
  });

  it('aligns two buckets and switches metric without changing labels', () => {
    const res = response({
      rows: [
        row({ bucket_start: '2026-12-25T00:00:00.000Z', requests: 2, cost_usd: 0.001 }),
        row({ bucket_start: '2026-12-26T00:00:00.000Z', requests: 3, cost_usd: 0.002 }),
      ],
    });
    const requests = buildAnalyticsChart(res, 'requests', 'day');
    expect(requests.labels).toEqual(['Dec 25', 'Dec 26']);
    expect(requests.series).toEqual([{ key: 'requests', label: 'requests', values: [2, 3] }]);
    const cost = buildAnalyticsChart(res, 'cost_usd', 'day');
    expect(cost.labels).toEqual(requests.labels);
    expect(cost.series).toEqual([{ key: 'cost_usd', label: 'cost_usd', values: [0.001, 0.002] }]);
  });

  it('folds groups beyond the top 5 into Others', () => {
    const rows: AnalyticsRow[] = Array.from({ length: 7 }, (_, i) =>
      row({
        bucket_start: '2026-12-26T00:00:00.000Z',
        model: `m${i}`,
        requests: i + 1,
      }),
    );
    const chart = buildAnalyticsChart(response({ group_by: ['model'], rows }), 'requests', 'day');
    expect(chart.labels).toEqual(['Dec 26']);
    expect(chart.series.map((s) => s.key)).toEqual(['m6', 'm5', 'm4', 'm3', 'm2', '__others__']);
    expect(chart.series.find((s) => s.key === '__others__')).toMatchObject({ label: 'Others', values: [3] });
  });

  it('uses totals for a single bar only when the total is non-zero', () => {
    const chart = buildAnalyticsChart(
      response({ bucket: 'none', totals: metrics({ requests: 0, tokens_in: 10, tokens_out: 5 }) }),
      'tokens',
      'none',
    );
    expect(chart).toEqual({ labels: ['Total'], series: [{ key: 'tokens', label: 'tokens', values: [15] }] });
    const empty = buildAnalyticsChart(response({ bucket: 'none', totals: metrics() }), 'requests', 'none');
    expect(empty).toEqual({ labels: [], series: [] });
  });
});

describe('analytics KPI hints', () => {
  it('pluralises 1 error and words attempts vs requests', () => {
    expect(errorRateHint(metrics({ errors: 1 }))).toBe('1 error');
    expect(errorRateHint(metrics({ errors: 0 }))).toBe('0 errors');
    expect(errorRateHint(metrics({ errors: 2 }))).toBe('2 errors');
    expect(requestsHint('requests', metrics({ errors: 1 }))).toBe('1 error');
    expect(requestsHint('attempts', metrics({ attempts: 6, errors: 1 }))).toBe('6 attempts · distinct requests');
    expect(costHint('requests')).toContain('request cost');
    expect(costHint('attempts')).toContain('attempts cost');
  });

  it('avoids zero percentiles when there are no timed rows', () => {
    expect(latencyHint(null)).toBe('no timed requests yet');
    expect(latencyHint(metrics({ requests: 0, latency_ms_max: 0 }))).toBe('no timed requests yet');
    expect(
      latencyHint(metrics({ requests: 5, latency_ms_avg: 906, latency_ms_max: 2500, latency_ms_p50: 800, latency_ms_p95: 2000 })),
    ).toBe('max 2.50 s · p50 800 ms · p95 2.00 s');
    expect(latencyHint(metrics({ requests: 5, latency_ms_avg: 10, latency_ms_max: 20 }))).toBe('max 20 ms');
  });

  it('summarises overview latency and renders a hint or em dash state', () => {
    expect(latencySummary([])).toEqual({ count: 0, avg: null, max: null });
    expect(latencySummary([{ latency_ms: 100 }, { latency_ms: null }, { latency_ms: 300 }])).toEqual({
      count: 2,
      avg: 200,
      max: 300,
    });
    expect(overviewLatencyHint(latencySummary([]))).toBe('no timed requests yet');
    expect(overviewLatencyHint({ count: 1, avg: 250, max: 250 })).toBe('max 250 ms · 1 timed request');
    expect(overviewLatencyHint({ count: 3, avg: 10, max: 30 })).toBe('max 30 ms · 3 timed requests');
  });
});
