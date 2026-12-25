import { A } from '@solidjs/router';
import { For, Show, createEffect, createSignal } from 'solid-js';
import { PageHeader } from '../components/PageHeader';
import { Badge } from '../components/ui/Badge';
import { Button } from '../components/ui/Button';
import { Icon } from '../components/ui/Icon';
import { Input } from '../components/ui/Input';
import { Select } from '../components/ui/Select';
import { Spinner } from '../components/ui/Spinner';
import { EmptyState, ErrorState } from '../components/ui/States';
import { Table, TBody, TD, TH, THead, TR } from '../components/ui/Table';
import { adminApi, type RecordFilter } from '../lib/api';
import { formatMs, formatRelative, formatTimestamp, formatTokens, formatUsd } from '../lib/format';
import { recordStatusColor } from '../lib/status';
import type { BudgetStatus, RecordCounts, RecordRow } from '../lib/types';

const KINDS = ['chat', 'realtime', 'decision', 'audio_tts', 'audio_stt', 'embedding', 'image', 'mcp_tool'];
const STATUSES = ['ok', 'error', 'cancelled'];
const LIMITS = [25, 50, 100, 200, 500];

interface Filters {
  kind: string;
  status: string;
  model: string;
  alias: string;
  plugin: string;
  limit: number;
}

export function Records() {
  const [kind, setKind] = createSignal('');
  const [status, setStatus] = createSignal('');
  const [model, setModel] = createSignal('');
  const [alias, setAlias] = createSignal('');
  const [plugin, setPlugin] = createSignal('');
  const [limit, setLimit] = createSignal(50);
  const [applied, setApplied] = createSignal<Filters>({
    kind: '',
    status: '',
    model: '',
    alias: '',
    plugin: '',
    limit: 50,
  });

  const [items, setItems] = createSignal<RecordRow[]>([]);
  const [counts, setCounts] = createSignal<RecordCounts | null>(null);
  const [budget, setBudget] = createSignal<BudgetStatus | null>(null);
  const [loading, setLoading] = createSignal(false);
  const [loadingMore, setLoadingMore] = createSignal(false);
  const [exporting, setExporting] = createSignal(false);
  const [hasMore, setHasMore] = createSignal(false);
  const [error, setError] = createSignal<unknown>(null);
  const [loadedAt, setLoadedAt] = createSignal(0);

  const apply = (overrides: Partial<Filters> = {}) => {
    setApplied({
      kind: overrides.kind ?? kind(),
      status: overrides.status ?? status(),
      model: overrides.model ?? model(),
      alias: overrides.alias ?? alias(),
      plugin: overrides.plugin ?? plugin(),
      limit: overrides.limit ?? limit(),
    });
  };

  const load = async (reset: boolean) => {
    const filters = applied();
    if (reset) {
      setLoading(true);
      setError(null);
    } else {
      setLoadingMore(true);
    }
    try {
      const filter: RecordFilter = { limit: filters.limit };
      if (filters.kind) filter.kind = filters.kind;
      if (filters.status) filter.status = filters.status;
      if (filters.model.trim()) filter.model = filters.model.trim();
      if (filters.alias.trim()) filter.alias = filters.alias.trim();
      if (filters.plugin.trim()) filter.plugin = filters.plugin.trim();
      if (!reset) {
        const last = items().at(-1);
        if (last) filter.before = `${last.started_at}:${last.id}`;
      }
      const response = await adminApi.records.list(filter);
      const page = response.items;
      setItems(reset ? page : [...items(), ...page]);
      if (reset) {
        setCounts(response.counts ?? null);
        setBudget(response.budget ?? null);
      }
      setHasMore(page.length === filters.limit);
      setLoadedAt(Date.now());
    } catch (err) {
      setError(err);
    } finally {
      setLoading(false);
      setLoadingMore(false);
    }
  };

  createEffect(() => {
    applied();
    void load(true);
  });

  const totalCost = () => items().reduce((sum, item) => sum + (item.cost_usd || 0), 0);

  const exportCsv = async () => {
    const filters = applied();
    // CSV exports all matching rows; pagination is ignored (D142).
    const filter: RecordFilter = {};
    if (filters.kind) filter.kind = filters.kind;
    if (filters.status) filter.status = filters.status;
    if (filters.model.trim()) filter.model = filters.model.trim();
    if (filters.alias.trim()) filter.alias = filters.alias.trim();
    if (filters.plugin.trim()) filter.plugin = filters.plugin.trim();
    setExporting(true);
    try {
      const csv = await adminApi.records.exportCsv(filter);
      const blob = new Blob([csv], { type: 'text/csv;charset=utf-8' });
      const url = URL.createObjectURL(blob);
      const link = document.createElement('a');
      link.href = url;
      link.download = 'records.csv';
      document.body.appendChild(link);
      link.click();
      link.remove();
      URL.revokeObjectURL(url);
    } catch (err) {
      setError(err);
    } finally {
      setExporting(false);
    }
  };

  return (
    <div>
      <PageHeader
        title="Records"
        description="Request records (one row per client operation that reaches a provider or runs a catalog tool) and their attempts. Ordered started_at DESC, id DESC."
        actions={
          <div class="flex gap-2">
            <Button variant="outline" size="sm" loading={exporting()} onClick={() => void exportCsv()}>
              <Icon name="download" />
              Export CSV
            </Button>
            <Button variant="outline" size="sm" loading={loading()} onClick={() => void load(true)}>
              <Icon name="refresh" />
              Refresh
            </Button>
          </div>
        }
      />

      <form
        class="mb-4 flex flex-col gap-2 rounded-xl border border-border bg-card p-3 sm:flex-row sm:flex-wrap sm:items-end"
        onSubmit={(event) => {
          event.preventDefault();
          apply();
        }}
      >
        <div class="flex flex-col gap-1 sm:w-40">
          <span class="text-xs font-medium text-muted-foreground">Kind</span>
          <Select
            value={kind()}
            onChange={(event) => {
              const value = event.currentTarget.value;
              setKind(value);
              apply({ kind: value });
            }}
          >
            <option value="">All kinds</option>
            <For each={KINDS}>{(item) => <option value={item}>{item}</option>}</For>
          </Select>
        </div>
        <div class="flex flex-col gap-1 sm:w-36">
          <span class="text-xs font-medium text-muted-foreground">Status</span>
          <Select
            value={status()}
            onChange={(event) => {
              const value = event.currentTarget.value;
              setStatus(value);
              apply({ status: value });
            }}
          >
            <option value="">All statuses</option>
            <For each={STATUSES}>{(item) => <option value={item}>{item}</option>}</For>
          </Select>
        </div>
        <div class="flex flex-1 flex-col gap-1 sm:min-w-40">
          <span class="text-xs font-medium text-muted-foreground">Model</span>
          <Input
            class="h-9 text-sm"
            placeholder="exact model as requested"
            value={model()}
            onInput={(event) => setModel(event.currentTarget.value)}
          />
        </div>
        <div class="flex flex-col gap-1 sm:w-36">
          <span class="text-xs font-medium text-muted-foreground">Alias</span>
          <Input
            class="h-9 text-sm"
            placeholder="alias name"
            value={alias()}
            onInput={(event) => setAlias(event.currentTarget.value)}
          />
        </div>
        <div class="flex flex-col gap-1 sm:w-40">
          <span class="text-xs font-medium text-muted-foreground">Plugin</span>
          <Input
            class="h-9 text-sm"
            placeholder="plugin_id"
            value={plugin()}
            onInput={(event) => setPlugin(event.currentTarget.value)}
          />
        </div>
        <div class="flex flex-col gap-1 sm:w-28">
          <span class="text-xs font-medium text-muted-foreground">Limit</span>
          <Select
            value={String(limit())}
            onChange={(event) => {
              const value = Number(event.currentTarget.value);
              setLimit(value);
              apply({ limit: value });
            }}
          >
            <For each={LIMITS}>{(item) => <option value={String(item)}>{item}</option>}</For>
          </Select>
        </div>
        <div class="flex gap-2">
          <Button type="submit" size="sm" class="h-9">
            <Icon name="filter" />
            Apply
          </Button>
          <Button
            variant="ghost"
            size="sm"
            class="h-9"
            onClick={() => {
              setKind('');
              setStatus('');
              setModel('');
              setAlias('');
              setPlugin('');
              setLimit(50);
              setApplied({ kind: '', status: '', model: '', alias: '', plugin: '', limit: 50 });
            }}
          >
            Reset
          </Button>
        </div>
      </form>

      <Show when={error()}>
        <ErrorState error={error()} onRetry={() => void load(true)} class="mb-4" />
      </Show>

      <Show when={loading() && items().length === 0}>
        <Spinner label="Loading records…" />
      </Show>

      <Show when={!loading() || items().length > 0}>
        <Show
          when={items().length > 0}
          fallback={
            <Show when={!loading() && !error()}>
              <EmptyState
                icon="history"
                title="No records"
                description={
                  applied().kind || applied().status || applied().model || applied().alias || applied().plugin
                    ? 'No request records match these filters. Reset them or widen the window.'
                    : 'Records appear here once the router serves requests through the data plane or MCP.'
                }
              />
            </Show>
          }
        >
          <div class="mb-2 flex flex-wrap items-center justify-between gap-2 text-xs text-muted-foreground">
            <span>
              Showing <span class="font-semibold text-foreground">{items().length}</span> of{' '}
              <span class="font-semibold text-foreground">{counts()?.requests ?? '—'}</span> matching records · cost sum{' '}
              <span class="font-semibold text-foreground">{formatUsd(totalCost())}</span>
              <Show when={counts()}>
                {(c) => (
                  <span>
                    {' '}· filtered total <span class="font-semibold text-foreground">{formatUsd(c().cost_usd)}</span>
                  </span>
                )}
              </Show>
              <Show when={budget()?.budget_usd && budget()!.budget_usd > 0}>
                <span>
                  {' '}· budget <span class="font-semibold text-foreground">{formatUsd(budget()!.spent_usd)}</span> /{' '}
                  {formatUsd(budget()!.budget_usd)} {budget()!.period} · remaining{' '}
                  <span class="font-semibold text-foreground">{formatUsd(budget()!.remaining_usd ?? 0)}</span>
                </span>
              </Show>
              {loadedAt() ? ` · loaded ${formatRelative(loadedAt())}` : ''}
            </span>
            <span class="font-mono text-[11px]">
              limit {applied().limit}
              {hasMore() ? ' · more available' : ' · end reached'}
            </span>
          </div>
          <Table>
            <THead>
              <TR class="border-0">
                <TH>Started</TH>
                <TH>Id</TH>
                <TH>Kind</TH>
                <TH>Model / entry</TH>
                <TH>Status</TH>
                <TH class="text-right">HTTP</TH>
                <TH class="text-right">Latency</TH>
                <TH class="text-right">Tokens in / out</TH>
                <TH class="text-right">Cost</TH>
                <TH class="text-right">Attempts</TH>
                <TH>Error</TH>
              </TR>
            </THead>
            <TBody>
              <For each={items()}>
                {(record) => (
                  <TR>
                    <TD class="whitespace-nowrap text-xs text-muted-foreground" title={formatTimestamp(record.started_at)}>
                      {formatRelative(record.started_at)}
                    </TD>
                    <TD>
                      <A
                        href={`/records/${encodeURIComponent(record.id)}`}
                        class="font-mono text-[11px] text-brand hover:underline"
                        title={record.id}
                      >
                        {record.id.slice(0, 8)}…{record.id.slice(-4)}
                      </A>
                    </TD>
                    <TD>
                      <Badge color="gray">{record.kind}</Badge>
                    </TD>
                    <TD class="max-w-[200px]">
                      <div class="truncate font-mono text-xs" title={record.model ?? record.entry ?? undefined}>
                        {record.model ?? record.entry ?? '—'}
                      </div>
                      <Show when={record.model && record.entry}>
                        <div class="truncate font-mono text-[11px] text-muted-foreground">{record.entry}</div>
                      </Show>
                    </TD>
                    <TD>
                      <Badge color={recordStatusColor(record.status)}>{record.status}</Badge>
                    </TD>
                    <TD class="text-right tabular-nums">{record.http_status ?? '—'}</TD>
                    <TD class="text-right whitespace-nowrap tabular-nums">{formatMs(record.latency_ms)}</TD>
                    <TD class="text-right whitespace-nowrap tabular-nums">
                      {formatTokens(record.tokens_in)} / {formatTokens(record.tokens_out)}
                    </TD>
                    <TD class="text-right whitespace-nowrap tabular-nums">{formatUsd(record.cost_usd)}</TD>
                    <TD class="text-right tabular-nums">{record.attempts}</TD>
                    <TD class="max-w-[180px]">
                      <Show when={record.error_code || record.error_message}>
                        <span class="font-mono text-[11px] text-destructive" title={record.error_message ?? ''}>
                          {record.error_code ?? record.error_message}
                        </span>
                      </Show>
                    </TD>
                  </TR>
                )}
              </For>
            </TBody>
          </Table>
          <div class="mt-4 flex items-center justify-center gap-3">
            <Show
              when={hasMore()}
              fallback={<span class="text-xs text-muted-foreground">End of results — {items().length} loaded.</span>}
            >
              <Button variant="outline" size="sm" loading={loadingMore()} onClick={() => void load(false)}>
                <Icon name="chevron-down" />
                Load more ({applied().limit})
              </Button>
            </Show>
          </div>
        </Show>
      </Show>
    </div>
  );
}
