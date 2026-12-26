import { For, Show, createMemo, createResource, createSignal } from 'solid-js';
import { PageHeader } from '../components/PageHeader';
import {
  Badge,
  Button,
  Card,
  Chart,
  DataTable,
  EmptyState,
  ErrorState,
  Icon,
  Input,
  MetricCard,
  SegmentedSwitch,
  Select,
  Spinner,
  TD,
  TR,
  type Column,
} from '../uikit';
import { adminApi, errorMessage } from '../lib/api';
import { formatMs, formatTokens, formatUsd, formatUsdFixed } from '../lib/format';
import { toast } from '../lib/toast';
import type {
  AnalyticsBucket,
  AnalyticsMetrics,
  AnalyticsOrderBy,
  AnalyticsQuery,
  AnalyticsRange,
  AnalyticsRow,
  AnalyticsSource,
} from '../lib/types';

const KINDS = ['chat', 'realtime', 'decision', 'audio_tts', 'audio_stt', 'embedding', 'image', 'mcp_tool'];
const STATUSES = ['ok', 'error', 'cancelled'];

const GROUP_OPTIONS: Record<AnalyticsSource, { group: string; label: string }[]> = {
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

const ORDER_OPTIONS: { value: AnalyticsOrderBy; label: string }[] = [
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

type ChartMetric = 'requests' | 'errors' | 'cost_usd' | 'tokens' | 'latency_ms_avg';

const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

function bucketLabel(iso: string | undefined, bucket: AnalyticsBucket): string {
  if (!iso) return '';
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  const pad = (n: number) => String(n).padStart(2, '0');
  if (bucket === 'hour') return `${MONTHS[date.getMonth()]} ${date.getDate()} ${pad(date.getHours())}:00`;
  if (bucket === 'month') return `${MONTHS[date.getMonth()]} ${date.getFullYear()}`;
  return `${MONTHS[date.getMonth()]} ${date.getDate()}`;
}

function dimLabel(dim: string): string {
  const map: Record<string, string> = {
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
  return map[dim] ?? dim;
}

function metricValue(row: AnalyticsRow, metric: ChartMetric): number {
  switch (metric) {
    case 'tokens':
      return (row.tokens_in ?? 0) + (row.tokens_out ?? 0);
    case 'latency_ms_avg':
      return row.latency_ms_avg ?? 0;
    default:
      return Number(row[metric] ?? 0) || 0;
  }
}

function formatMetricValue(value: number, metric: ChartMetric): string {
  if (metric === 'cost_usd') return formatUsd(value);
  if (metric === 'latency_ms_avg') return formatMs(value);
  if (metric === 'tokens') return formatTokens(value);
  return formatTokens(value);
}

export function Analytics() {
  const [source, setSource] = createSignal<AnalyticsSource>('requests');
  const [range, setRange] = createSignal<AnalyticsRange>('7d');
  const [bucket, setBucket] = createSignal<AnalyticsBucket>('day');
  const [groupBy, setGroupBy] = createSignal('model');
  const [orderBy, setOrderBy] = createSignal<AnalyticsOrderBy>('bucket_start');
  const [order, setOrder] = createSignal<'asc' | 'desc'>('asc');
  const [limit, setLimit] = createSignal(100);
  const [kind, setKind] = createSignal('');
  const [status, setStatus] = createSignal('');
  const [modelDraft, setModelDraft] = createSignal('');
  const [pluginDraft, setPluginDraft] = createSignal('');
  const [appliedModel, setAppliedModel] = createSignal('');
  const [appliedPlugin, setAppliedPlugin] = createSignal('');
  const [chartMetric, setChartMetric] = createSignal<ChartMetric>('requests');
  const [refreshing, setRefreshing] = createSignal(false);
  const [exporting, setExporting] = createSignal(false);

  const query = (): AnalyticsQuery => {
    const src = source();
    const b = bucket();
    const q: AnalyticsQuery = {
      source: src,
      range: range(),
      bucket: b,
      limit: limit(),
    };
    if (groupBy()) q.group_by = groupBy();
    if (b !== 'none' || orderBy() !== 'bucket_start') {
      q.order_by = orderBy();
      q.order = order();
    }
    if (src === 'requests' && appliedModel().trim()) q.model = appliedModel().trim();
    if (src === 'attempts' && appliedPlugin().trim()) q.plugin_id = appliedPlugin().trim();
    if (kind()) q.kind = kind();
    if (status()) q.status = status();
    if (src === 'requests') q.percentiles = 'p50,p95';
    return q;
  };

  const [data, { refetch }] = createResource(query, async (args) => await adminApi.analytics.query(args));

  const refresh = async () => {
    setRefreshing(true);
    try {
      await refetch();
    } finally {
      setRefreshing(false);
    }
  };

  const changeSource = (next: string) => {
    const value = next as AnalyticsSource;
    setSource(value);
    const valid = GROUP_OPTIONS[value].some((option) => option.group === groupBy());
    if (!valid && groupBy()) setGroupBy(GROUP_OPTIONS[value][0]!.group);
    setAppliedModel('');
    setAppliedPlugin('');
    setModelDraft('');
    setPluginDraft('');
  };

  const applyFilters = () => {
    setAppliedModel(modelDraft());
    setAppliedPlugin(pluginDraft());
  };

  const reset = () => {
    setSource('requests');
    setRange('7d');
    setBucket('day');
    setGroupBy('model');
    setOrderBy('bucket_start');
    setOrder('asc');
    setLimit(100);
    setKind('');
    setStatus('');
    setModelDraft('');
    setPluginDraft('');
    setAppliedModel('');
    setAppliedPlugin('');
    setChartMetric('requests');
  };

  const exportCsv = async () => {
    setExporting(true);
    try {
      const csv = await adminApi.analytics.exportCsv(query());
      const blob = new Blob([csv], { type: 'text/csv;charset=utf-8' });
      const url = URL.createObjectURL(blob);
      const link = document.createElement('a');
      link.href = url;
      link.download = 'analytics.csv';
      document.body.appendChild(link);
      link.click();
      link.remove();
      URL.revokeObjectURL(url);
    } catch (err) {
      toast.error(errorMessage(err));
    } finally {
      setExporting(false);
    }
  };

  const totals = (): AnalyticsMetrics | null => data()?.totals ?? null;
  const rows = () => data()?.rows ?? [];

  const chart = createMemo(() => {
    const response = data();
    const metric = chartMetric();
    const responseBucket = response?.bucket ?? bucket();
    if (!response) return { labels: [] as string[], series: [] as { key: string; label?: string; values: number[] }[] };
    const dims = response.group_by ?? [];
    const allRows = response.rows ?? [];
    if (responseBucket === 'none') {
      if (dims.length === 0) {
        const value = metric === 'tokens' ? response.totals.tokens_in + response.totals.tokens_out : metricValue({ ...response.totals } as AnalyticsRow, metric);
        return { labels: ['Total'], series: [{ key: metric, label: metric, values: [value] }] };
      }
      // Group totals as bars when no time bucket is selected.
      const sums = new Map<string, number>();
      for (const row of allRows) {
        const key = dims.map((dim) => String(row[dim] ?? '(none)')).join(' / ');
        sums.set(key, (sums.get(key) ?? 0) + metricValue(row, metric));
      }
      const top = [...sums.entries()].sort((a, b) => b[1] - a[1]).slice(0, 8);
      return {
        labels: top.map(([key]) => key),
        series: [{ key: metric, label: metric, values: top.map(([, value]) => value) }],
      };
    }
    const bucketStarts = [...new Set(allRows.map((row) => String(row.bucket_start ?? '')))].filter(Boolean).sort();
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
    // Top 5 groups by metric, the rest folded into Others.
    const groupSums = new Map<string, number>();
    for (const row of allRows) {
      const key = dims.map((dim) => String(row[dim] ?? '(none)')).join(' / ');
      groupSums.set(key, (groupSums.get(key) ?? 0) + metricValue(row, metric));
    }
    const ranked = [...groupSums.entries()].sort((a, b) => b[1] - a[1]).map(([key]) => key);
    const same = [...new Set(ranked.slice(0, 5))];
    const hasOthers = ranked.length > 5;
    const keys = hasOthers ? [...same, '__others__'] : same;
    const byKey = new Map<string, Map<string, number>>();
    for (const key of keys) byKey.set(key, new Map());
    for (const row of allRows) {
      const groupKey = dims.map((dim) => String(row[dim] ?? '(none)')).join(' / ');
      const target = same.includes(groupKey) ? groupKey : '__others__';
      if (!byKey.has(target)) continue;
      const bucketKey = String(row.bucket_start ?? '');
      const map = byKey.get(target)!;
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
  });

  const metricColumns = createMemo<Column<AnalyticsRow>[]>(() => {
    const response = data();
    if (!response) return [];
    const columns: Column<AnalyticsRow>[] = [];
    const dims = response.group_by ?? [];
    if (response.bucket !== 'none') {
      columns.push({
        name: 'bucket_start',
        label: 'Bucket',
        render: (row) => (
          <span class="text-xs text-muted-foreground">
            {bucketLabel(row.bucket_start ?? undefined, response.bucket)}
          </span>
        ),
      });
    }
    for (const dim of dims) {
      columns.push({
        name: dim,
        label: dimLabel(dim),
        render: (row) => {
          const value = row[dim];
          if (value === null || value === undefined || value === '') {
            return <span class="text-muted-foreground">—</span>;
          }
          if (dim === 'status' || dim === 'kind' || dim === 'request_kind' || dim === 'wire_format') {
            return <Badge color={dim === 'status' ? (value === 'ok' ? 'green' : value === 'error' ? 'red' : 'amber') : 'gray'}>{String(value)}</Badge>;
          }
          return <span class="font-mono text-xs">{String(value)}</span>;
        },
      });
    }
    const num = (label: string, render: (row: AnalyticsMetrics) => string): Column<AnalyticsRow> => ({
      name: label.toLowerCase().replace(/[^a-z0-9]+/g, '_'),
      label,
      align: 'right',
      render: (row) => <span class="tabular-nums">{render(row)}</span>,
    });
    columns.push(num('Requests', (m) => String(m.requests)));
    columns.push(num('Errors', (m) => String(m.errors)));
    columns.push(num('Error rate', (m) => `${(m.error_rate * 100).toFixed(2)}%`));
    if (response.source === 'attempts') columns.push(num('Attempts', (m) => String(m.attempts ?? 0)));
    columns.push(num('Tokens in', (m) => formatTokens(m.tokens_in)));
    columns.push(num('Tokens out', (m) => formatTokens(m.tokens_out)));
    columns.push(num('Cached in', (m) => formatTokens(m.cached_tokens_in)));
    columns.push(num('Cost', (m) => formatUsd(m.cost_usd)));
    columns.push(num('Latency avg', (m) => (m.latency_ms_avg === null ? '—' : formatMs(m.latency_ms_avg))));
    columns.push(num('Latency max', (m) => (m.latency_ms_max === null ? '—' : formatMs(m.latency_ms_max))));
    if (response.totals.latency_ms_p50 !== undefined || response.rows.some((row) => row.latency_ms_p50 !== undefined)) {
      columns.push(num('p50', (m) => (m.latency_ms_p50 === undefined ? '—' : formatMs(m.latency_ms_p50))));
    }
    if (response.totals.latency_ms_p95 !== undefined || response.rows.some((row) => row.latency_ms_p95 !== undefined)) {
      columns.push(num('p95', (m) => (m.latency_ms_p95 === undefined ? '—' : formatMs(m.latency_ms_p95))));
    }
    return columns;
  });

  const totalsRow = () => {
    const response = data();
    if (!response || metricColumns().length === 0) return null;
    const t = response.totals;
    const cells: (string | null)[] = [];
    const dimCount = (response.group_by?.length ?? 0) + (response.bucket !== 'none' ? 1 : 0);
    for (let i = 0; i < dimCount; i++) cells.push(i === 0 ? 'Totals' : null);
    cells.push(String(t.requests));
    cells.push(String(t.errors));
    cells.push(`${(t.error_rate * 100).toFixed(2)}%`);
    if (response.source === 'attempts') cells.push(String(t.attempts ?? 0));
    cells.push(formatTokens(t.tokens_in));
    cells.push(formatTokens(t.tokens_out));
    cells.push(formatTokens(t.cached_tokens_in));
    cells.push(formatUsd(t.cost_usd));
    cells.push(t.latency_ms_avg === null ? '—' : formatMs(t.latency_ms_avg));
    cells.push(t.latency_ms_max === null ? '—' : formatMs(t.latency_ms_max));
    const hasP50 = metricColumns().some((column) => column.label === 'p50');
    const hasP95 = metricColumns().some((column) => column.label === 'p95');
    if (hasP50) cells.push(t.latency_ms_p50 === undefined ? '—' : formatMs(t.latency_ms_p50));
    if (hasP95) cells.push(t.latency_ms_p95 === undefined ? '—' : formatMs(t.latency_ms_p95));
    return (
      <TR>
        <For each={cells}>
          {(cell, index) => (
            <Show
              when={cell !== null}
              fallback={<TD class="p-4 text-sm font-semibold"> </TD>}
            >
              <TD class={index() > dimCount - 1 ? 'p-4 text-right text-sm font-semibold whitespace-nowrap tabular-nums' : 'p-4 text-sm font-semibold'}>
                {cell}
              </TD>
            </Show>
          )}
        </For>
      </TR>
    );
  };

  const rangeItems = [
    { label: '24h', value: '24h' },
    { label: '7d', value: '7d' },
    { label: '30d', value: '30d' },
    { label: '90d', value: '90d' },
    { label: 'all', value: 'all' },
  ];
  const bucketItems = [
    { label: 'Hour', value: 'hour' },
    { label: 'Day', value: 'day' },
    { label: 'Week', value: 'week' },
    { label: 'Month', value: 'month' },
    { label: 'None (group total)', value: 'none' },
  ];
  const groupItems = () => [
    { label: 'No grouping (bucket only)', value: '' },
    ...GROUP_OPTIONS[source()].map((option) => ({ label: option.label, value: option.group })),
  ];
  const orderItems = () => ORDER_OPTIONS.map((option) => ({ label: option.label, value: option.value }));
  const kindItems = () => [
    { label: 'All kinds', value: '' },
    ...KINDS.map((item) => ({ label: item, value: item })),
  ];
  const statusItems = () => [
    { label: 'All statuses', value: '' },
    ...STATUSES.map((item) => ({ label: item, value: item })),
  ];
  const limitItems = () => [50, 100, 200, 500].map((item) => ({ label: String(item), value: String(item) }));
  const chartMetricItems = [
    { label: 'Requests', value: 'requests' },
    { label: 'Errors', value: 'errors' },
    { label: 'Cost USD', value: 'cost_usd' },
    { label: 'Tokens', value: 'tokens' },
    { label: 'Avg latency', value: 'latency_ms_avg' },
  ];

  const t = () => totals();

  return (
    <div>
      <PageHeader
        title="Analytics"
        description="Usage rollups across requests and attempts — KPI totals over the filtered range, a time series, a grouped table and CSV export. Attribution: requests come from request rows; provider/tool details come from attempts (never summed together)."
        actions={
          <>
            <Button variant="outline" size="sm" loading={exporting()} onClick={() => void exportCsv()}>
              <Icon name="ph:download-simple" />
              Export CSV
            </Button>
            <Button variant="outline" size="sm" loading={refreshing()} onClick={() => void refresh()}>
              <Icon name="ph:arrow-clockwise" />
              Refresh
            </Button>
          </>
        }
      />

      <Card class="mb-4 p-3">
        <div class="flex flex-col gap-3">
          <div class="flex flex-wrap items-center gap-3">
            <div class="flex items-center gap-2">
              <span class="text-xs font-medium text-muted-foreground">Source</span>
              <SegmentedSwitch
                size="sm"
                items={[
                  { label: 'Requests', value: 'requests' },
                  { label: 'Attempts', value: 'attempts' },
                ]}
                value={source()}
                onValueChange={changeSource}
              />
            </div>
            <div class="flex items-center gap-2">
              <span class="text-xs font-medium text-muted-foreground">Range</span>
              <SegmentedSwitch
                size="sm"
                items={rangeItems}
                value={range()}
                onValueChange={(value) => setRange(value as AnalyticsRange)}
              />
            </div>
            <div class="flex items-center gap-2">
              <span class="text-xs font-medium text-muted-foreground">Bucket</span>
              <Select
                items={bucketItems}
                value={bucket()}
                onValueChange={(value) => {
                  const next = value as AnalyticsBucket;
                  setBucket(next);
                  if (next === 'none' && orderBy() === 'bucket_start') {
                    setOrderBy('cost_usd');
                    setOrder('desc');
                  } else if (next !== 'none' && orderBy() === 'cost_usd' && order() === 'desc') {
                    setOrderBy('bucket_start');
                    setOrder('asc');
                  }
                }}
                class="w-44"
                ariaLabel="Bucket"
              />
            </div>
            <div class="flex items-center gap-2">
              <span class="text-xs font-medium text-muted-foreground">Group by</span>
              <Select
                items={groupItems()}
                value={groupBy()}
                onValueChange={setGroupBy}
                class="w-52"
                ariaLabel="Group by"
              />
            </div>
          </div>

          <div class="flex flex-wrap items-end gap-2">
            <Show
              when={source() === 'requests'}
              fallback={
                <div class="flex min-w-48 flex-1 flex-col gap-1 sm:max-w-56">
                  <span class="text-xs font-medium text-muted-foreground">Plugin</span>
                  <Input
                    class="h-9 text-sm"
                    placeholder="plugin_id"
                    value={pluginDraft()}
                    onInput={(event) => setPluginDraft(event.currentTarget.value)}
                    onKeyDown={(event) => {
                      if (event.key === 'Enter') applyFilters();
                    }}
                  />
                </div>
              }
            >
              <div class="flex min-w-48 flex-1 flex-col gap-1 sm:max-w-56">
                <span class="text-xs font-medium text-muted-foreground">Model</span>
                <Input
                  class="h-9 text-sm"
                  placeholder="exact model as requested"
                  value={modelDraft()}
                  onInput={(event) => setModelDraft(event.currentTarget.value)}
                  onKeyDown={(event) => {
                    if (event.key === 'Enter') applyFilters();
                  }}
                />
              </div>
            </Show>
            <div class="flex flex-col gap-1 sm:w-40">
              <span class="text-xs font-medium text-muted-foreground">Kind</span>
              <Select items={kindItems()} value={kind()} onValueChange={setKind} ariaLabel="Kind" />
            </div>
            <div class="flex flex-col gap-1 sm:w-36">
              <span class="text-xs font-medium text-muted-foreground">Status</span>
              <Select items={statusItems()} value={status()} onValueChange={setStatus} ariaLabel="Status" />
            </div>
            <div class="flex items-center gap-2">
              <Button size="sm" class="h-10" onClick={applyFilters}>
                <Icon name="ph:funnel" />
                Apply
              </Button>
              <Button variant="ghost" size="sm" class="h-10" onClick={reset}>
                Reset
              </Button>
            </div>
            <div class="flex flex-col gap-1 sm:w-44">
              <span class="text-xs font-medium text-muted-foreground">Order by</span>
              <Select
                items={orderItems()}
                value={orderBy()}
                onValueChange={(value) => setOrderBy(value as AnalyticsOrderBy)}
                ariaLabel="Order by"
              />
            </div>
            <div class="flex flex-col gap-1 sm:w-32">
              <span class="text-xs font-medium text-muted-foreground">Order</span>
              <Select
                items={[
                  { label: 'Ascending', value: 'asc' },
                  { label: 'Descending', value: 'desc' },
                ]}
                value={order()}
                onValueChange={(value) => setOrder(value as 'asc' | 'desc')}
                ariaLabel="Order"
              />
            </div>
            <div class="flex flex-col gap-1 sm:w-28">
              <span class="text-xs font-medium text-muted-foreground">Limit</span>
              <Select
                items={limitItems()}
                value={String(limit())}
                onValueChange={(value) => setLimit(Number(value))}
                ariaLabel="Limit"
              />
            </div>
          </div>
        </div>
      </Card>

      <Show when={data.error}>
        <ErrorState error={data.error} onRetry={() => void refetch()} class="mb-4" />
      </Show>

      <Show when={data.loading && !data()}>
        <Spinner class="size-6 text-muted-foreground" text="Loading analytics…" />
      </Show>

      <Show when={data()}>
        <div class="mb-4 grid grid-cols-1 gap-4 sm:grid-cols-2 xl:grid-cols-5">
          <MetricCard
            label="Requests"
            value={String(t()?.requests ?? 0)}
            hint={
              source() === 'attempts'
                ? `${t()?.attempts ?? 0} attempts · distinct requests`
                : `${t()?.errors ?? 0} errors`
            }
            loading={data.loading && !t()}
            tooltip="Total requests matching the current filters over the whole range (independent of limit)."
          />
          <MetricCard
            label="Error rate"
            value={`${((t()?.error_rate ?? 0) * 100).toFixed(2)}%`}
            hint={`${t()?.errors ?? 0} errors`}
            loading={data.loading && !t()}
            tooltip="errors / requests over the whole filtered range."
          />
          <MetricCard
            label="Tokens"
            value={`${formatTokens(t()?.tokens_in ?? 0)} in`}
            hint={`${formatTokens(t()?.tokens_out ?? 0)} out · ${formatTokens(t()?.cached_tokens_in ?? 0)} cached in`}
            loading={data.loading && !t()}
          />
          <MetricCard
            label="Cost"
            value={formatUsdFixed(t()?.cost_usd ?? 0)}
            hint="USD · sum of attempts cost over the filtered range"
            loading={data.loading && !t()}
          />
          <MetricCard
            label="Latency"
            value={t()?.latency_ms_avg != null ? formatMs(t()!.latency_ms_avg) : '—'}
            hint={`max ${t()?.latency_ms_max != null ? formatMs(t()!.latency_ms_max) : '—'}${
              t()?.latency_ms_p50 !== undefined ? ` · p50 ${formatMs(t()!.latency_ms_p50)}` : ''
            }${t()?.latency_ms_p95 !== undefined ? ` · p95 ${formatMs(t()!.latency_ms_p95)}` : ''}`}
            loading={data.loading && !t()}
            tooltip="Average latency across timed rows; percentiles p50/p95 are computed on raw ok requests when available."
          />
        </div>

        <Card class="mb-4">
          <div class="flex flex-wrap items-center justify-between gap-2 p-4 pb-0">
            <div>
              <h2 class="text-base font-semibold">
                {source() === 'requests' ? 'Requests over time' : 'Attempts over time'}
              </h2>
              <p class="mt-0.5 text-xs text-muted-foreground">
                {bucket() === 'none'
                  ? 'Bucket is None — showing group totals.'
                  : `Bucketed by ${bucket()} · ${groupBy() ? `grouped by ${dimLabel(groupBy())} (top 5 + Others)` : 'no grouping'}`}
              </p>
            </div>
            <div class="flex items-center gap-2">
              <span class="text-xs font-medium text-muted-foreground">Metric</span>
              <Select
                items={chartMetricItems}
                value={chartMetric()}
                onValueChange={(value) => setChartMetric(value as ChartMetric)}
                class="w-40"
                ariaLabel="Chart metric"
              />
            </div>
          </div>
          <div class="p-4">
            <Chart
              labels={chart().labels}
              series={chart().series}
              valueFormat={(value) => formatMetricValue(value, chartMetric())}
              emptyText="No rows for this selection — widen the range or clear filters."
            />
          </div>
        </Card>

        <div class="mb-2 flex flex-wrap items-center justify-between gap-2 text-xs text-muted-foreground">
          <span>
            <span class="font-semibold text-foreground">{data()!.rows.length}</span> rows returned
            <Show when={data()!.truncated}>
              {' '}
              · truncated at limit {limit()} — narrow the filters or raise the limit
            </Show>
            {' '}· range {data()!.from} → {data()!.to}
          </span>
          <span class="font-mono text-[11px]">
            source {data()!.source} · bucket {data()!.bucket} · generated {data()!.generated_at}
          </span>
        </div>

        <Show
          when={rows().length > 0}
          fallback={
            <Show when={!data.loading}>
              <EmptyState
                icon="ph:chart-bar"
                title="No analytics rows"
                description="No requests or attempts matched these filters in the selected range. Widen the range or clear the filters."
              />
            </Show>
          }
        >
          <DataTable
            columns={metricColumns()}
            data={rows()}
            rowKey={(row, index) => `${row.bucket_start ?? ''}:${index}`}
            footerRow={totalsRow() ?? undefined}
            nothingText="Nothing yet"
          />
        </Show>
      </Show>
    </div>
  );
}
