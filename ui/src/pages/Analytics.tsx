import { For, Show, batch, createMemo, createResource, createSignal } from 'solid-js';
import { DocsLink } from '../components/DocsLink';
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
import { adminApi, errorText } from '../lib/api';
import { formatMs, formatTokens, formatUsd, formatUsdFixed } from '../lib/format';
import {
  ANALYTICS_KINDS,
  ANALYTICS_STATUSES,
  GROUP_OPTIONS,
  ORDER_OPTIONS,
  bucketLabel,
  buildAnalyticsChart,
  buildAnalyticsQuery,
  clampGroupBy,
  costHint,
  dimLabel,
  errorRateHint,
  formatMetricValue,
  latencyHint,
  requestsHint,
  switchAnalyticsSource,
  type ChartMetric,
} from '../lib/analytics';
import { formatUtcRange, formatUtcTimestamp } from '../lib/time';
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

  // Effective group_by is clamped to the source as a derived signal, so the resource can
  // never observe a stale source/group_by pair during a switch.
  const effectiveGroupBy = createMemo(() => clampGroupBy(source(), groupBy()));

  const query = (): AnalyticsQuery =>
    buildAnalyticsQuery({
      source: source(),
      range: range(),
      bucket: bucket(),
      groupBy: effectiveGroupBy(),
      orderBy: orderBy(),
      order: order(),
      limit: limit(),
      kind: kind(),
      status: status(),
      model: appliedModel(),
      pluginId: appliedPlugin(),
    });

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
    const switched = switchAnalyticsSource(
      { source: source(), groupBy: groupBy(), model: appliedModel(), pluginId: appliedPlugin() },
      value,
    );
    batch(() => {
      setSource(switched.source);
      setGroupBy(switched.groupBy);
      setAppliedModel(switched.model);
      setAppliedPlugin(switched.pluginId);
      setModelDraft('');
      setPluginDraft('');
    });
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
      toast.error(errorText(err));
    } finally {
      setExporting(false);
    }
  };

  const totals = (): AnalyticsMetrics | null => data()?.totals ?? null;
  const rows = () => data()?.rows ?? [];

  const chart = createMemo(() => buildAnalyticsChart(data(), chartMetric(), bucket()));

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
          return (
            <span class="block max-w-[170px] truncate font-mono text-xs" title={String(value)}>
              {String(value)}
            </span>
          );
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
    ...ANALYTICS_KINDS.map((item) => ({ label: item, value: item })),
  ];
  const statusItems = () => [
    { label: 'All statuses', value: '' },
    ...ANALYTICS_STATUSES.map((item) => ({ label: item, value: item })),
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
        description={
          <>
            Usage rollups across requests and attempts — KPI totals over the filtered range, a time series, a
            grouped table and CSV export. Attribution: requests come from request rows; provider/tool details come
            from attempts (never summed together). <DocsLink to="analytics">Analytics →</DocsLink>{' '}
            <DocsLink to="analyticsRetention">Retention →</DocsLink>
          </>
        }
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
                value={effectiveGroupBy()}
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
                  placeholder="full model id (exact match)"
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
          <p class="text-[11px] leading-snug text-muted-foreground">
            Analytics defaults to the last <span class="font-medium text-foreground">{range()}</span> (the raw
            API/MCP default is 30d). Model and plugin filters match exactly — use the full model or plugin id
            (no substring match). All API timestamps are UTC; relative ranges end now.
          </p>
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
            hint={requestsHint(source(), t())}
            loading={data.loading && !t()}
            tooltip="Total requests matching the current filters over the whole range (independent of limit)."
          />
          <MetricCard
            label="Error rate"
            value={`${((t()?.error_rate ?? 0) * 100).toFixed(2)}%`}
            hint={errorRateHint(t())}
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
            hint={costHint(source())}
            loading={data.loading && !t()}
          />
          <MetricCard
            label="Latency"
            value={t() && t()!.requests > 0 && t()!.latency_ms_avg != null ? formatMs(t()!.latency_ms_avg) : '—'}
            hint={latencyHint(t())}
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
              integer={chartMetric() === 'requests' || chartMetric() === 'errors' || chartMetric() === 'tokens'}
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
            {' '}· effective range <span class="font-medium text-foreground">{range()}</span> (default 7d) ·{' '}
            <span title="API timestamps are UTC">{formatUtcRange(data()!.from, data()!.to)}</span>
          </span>
          <span class="font-mono text-[11px]">
            source {data()!.source} · bucket {data()!.bucket} · generated {formatUtcTimestamp(data()!.generated_at)}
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
            dense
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
