import { A } from '@solidjs/router';
import { For, Show, createResource, createSignal } from 'solid-js';
import { PageHeader } from '../components/PageHeader';
import { Badge } from '../components/ui/Badge';
import { Button } from '../components/ui/Button';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '../components/ui/Card';
import { Icon } from '../components/ui/Icon';
import { Spinner } from '../components/ui/Spinner';
import { EmptyState, ErrorState } from '../components/ui/States';
import { Table, TBody, TD, TH, THead, TR } from '../components/ui/Table';
import { adminApi } from '../lib/api';
import {
  formatMs,
  formatRelative,
  formatTokens,
  formatUsd,
  formatUsdFixed,
} from '../lib/format';
import type { Plugin, RecordRow } from '../lib/types';
import { pluginLabel } from '../lib/pluginHelp';
import { pluginStatusColor, recordStatusColor } from '../lib/status';

const RECENT_LIMIT = 500;

async function loadOverview() {
  const [plugins, models, tools, aliases, records, settings] = await Promise.all([
    adminApi.plugins.list(),
    adminApi.models.list(),
    adminApi.tools.list(),
    adminApi.aliases.list(),
    adminApi.records.list({ limit: RECENT_LIMIT }),
    adminApi.settings.list(),
  ]);
  return {
    plugins: plugins.items,
    models: models.items,
    tools: tools.items,
    aliases: aliases.items,
    records: records.items,
    settings: settings.items,
  };
}

function StatCard(props: {
  label: string;
  value: string;
  sub?: string;
  icon: string;
  href?: string;
  accent?: string;
}) {
  const body = (
    <Card class="h-full transition-colors hover:border-brand/40">
      <CardContent class="flex items-start justify-between gap-3 p-5">
        <div class="min-w-0">
          <div class="text-xs font-medium tracking-wide text-muted-foreground uppercase">{props.label}</div>
          <div class="mt-1.5 text-2xl font-bold tracking-tight tabular-nums">{props.value}</div>
          <Show when={props.sub}>
            <div class="mt-1 truncate text-xs text-muted-foreground">{props.sub}</div>
          </Show>
        </div>
        <div class={`flex size-10 shrink-0 items-center justify-center rounded-xl ${props.accent ?? 'bg-muted text-muted-foreground'}`}>
          <Icon name={props.icon} class="size-5" />
        </div>
      </CardContent>
    </Card>
  );
  return props.href ? (
    <A href={props.href} class="block">
      {body}
    </A>
  ) : (
    body
  );
}

export function Overview() {
  const [data, { refetch }] = createResource(loadOverview);
  const [refreshing, setRefreshing] = createSignal(false);

  const refresh = async () => {
    setRefreshing(true);
    try {
      await refetch();
    } finally {
      setRefreshing(false);
    }
  };

  const stats = () => {
    const value = data();
    if (!value) return null;
    const activePlugins = value.plugins.filter((p) => p.status === 'active').length;
    const failedPlugins = value.plugins.filter((p) => p.status !== 'active').length;
    const operatorModels = value.models.filter((m) => m.price_source === 'operator').length;
    const operatorTools = value.tools.filter((t) => t.price_source === 'operator').length;
    const ok = value.records.filter((r) => r.status === 'ok').length;
    const errors = value.records.filter((r) => r.status === 'error').length;
    const cancelled = value.records.filter((r) => r.status === 'cancelled').length;
    const totalCost = value.records.reduce((sum, r) => sum + (r.cost_usd || 0), 0);
    const totalTokensIn = value.records.reduce((sum, r) => sum + (r.tokens_in || 0), 0);
    const totalTokensOut = value.records.reduce((sum, r) => sum + (r.tokens_out || 0), 0);
    const avgLatency =
      value.records.length > 0
        ? value.records.reduce((sum, r) => sum + (r.latency_ms || 0), 0) / value.records.length
        : 0;
    const surfaces = new Map<string, number>();
    for (const model of value.models) {
      surfaces.set(model.surface, (surfaces.get(model.surface) ?? 0) + 1);
    }
    const surfaceList = [...surfaces.entries()].sort((a, b) => b[1] - a[1]);
    const maxSurface = Math.max(1, ...surfaceList.map(([, count]) => count));
    return {
      activePlugins,
      failedPlugins,
      operatorModels,
      operatorTools,
      ok,
      errors,
      cancelled,
      totalCost,
      totalTokensIn,
      totalTokensOut,
      avgLatency,
      surfaceList,
      maxSurface,
      canonicalModels: new Set(value.models.map((m) => m.name)).size,
      unsavedSettings: value.settings.filter((s) => s.required && s.value === null).length,
    };
  };

  return (
    <div>
      <PageHeader
        title="Overview"
        description="Router status and quick stats from the live admin API."
        actions={
          <>
            <A href="/connect">
              <Button size="sm">
                <Icon name="key" />
                Connect a client
              </Button>
            </A>
            <Button variant="outline" size="sm" loading={refreshing()} onClick={refresh}>
              <Icon name="refresh" />
              Refresh
            </Button>
          </>
        }
      />

      <Show when={data.error}>
        <ErrorState error={data.error} onRetry={() => void refetch()} class="mb-6" />
      </Show>

      <Show when={data.loading && !data()}>
        <Spinner label="Loading router state…" />
      </Show>

      <Show when={data()}>
        {(value) => {
          const s = () => stats()!;
          const connected = () => value().records.length > 0;
          const hasKey = () => value().plugins.length > 0 && s().unsavedSettings === 0;
          const firstRun = () => !connected() || !hasKey();
          const stepDone = (done: boolean) =>
            `flex size-5 shrink-0 items-center justify-center rounded-full text-xs font-bold ${
              done ? 'bg-success/15 text-success' : 'bg-brand/15 text-brand'
            }`;
          return (
            <div class="flex flex-col gap-6">
              <Show when={firstRun()}>
                <Card class="border-brand/30 bg-brand/5">
                  <CardHeader>
                    <CardTitle>Get started</CardTitle>
                    <CardDescription>
                      Three steps from a fresh install to your first routed request — no agent experience
                      needed. The router is already running and you are signed in.
                    </CardDescription>
                  </CardHeader>
                  <CardContent class="flex flex-col gap-3">
                    <div class="grid grid-cols-1 gap-3 sm:grid-cols-3">
                      <A
                        href="/connect"
                        class="flex flex-col gap-1 rounded-lg border border-border bg-background p-3 transition-colors hover:border-brand/50"
                      >
                        <div class="flex items-center gap-2 text-sm font-medium">
                          <span class={stepDone(true)}>
                            <Icon name="check" class="size-3" />
                          </span>
                          1. Start &amp; connect an agent
                        </div>
                        <span class="text-xs text-muted-foreground">
                          The router is started — <code class="text-foreground">atomic-router connect</code>{' '}
                          prints its live URLs and the admin token path. On Connect, copy a ready snippet for
                          Freehand, Claude Code, Cursor, the OpenAI SDK or any MCP client.
                        </span>
                      </A>
                      <A
                        href={value().plugins.length === 0 ? '/plugins' : '/settings'}
                        class="flex flex-col gap-1 rounded-lg border border-border bg-background p-3 transition-colors hover:border-brand/50"
                      >
                        <div class="flex items-center gap-2 text-sm font-medium">
                          <span class={stepDone(hasKey())}>
                            <Show when={hasKey()} fallback={<>2</>}>
                              <Icon name="check" class="size-3" />
                            </Show>
                          </span>
                          {value().plugins.length === 0 ? '2. Add a provider plugin' : '2. Set a provider key'}
                        </div>
                        <span class="text-xs text-muted-foreground">
                          {value().plugins.length === 0
                            ? 'Install a provider plugin to add chat models, tools and media entries. The default install ships eight plugins.'
                            : s().unsavedSettings > 0
                              ? `${s().unsavedSettings} required setting${s().unsavedSettings === 1 ? '' : 's'} still unset. Each plugin page says what it does, what it costs and where to get its key.`
                              : 'All required plugin keys are set.'}
                        </span>
                      </A>
                      <A
                        href={connected() ? '/records' : '/tools'}
                        class="flex flex-col gap-1 rounded-lg border border-border bg-background p-3 transition-colors hover:border-brand/50"
                      >
                        <div class="flex items-center gap-2 text-sm font-medium">
                          <span class={stepDone(connected())}>
                            <Show when={connected()} fallback={<>3</>}>
                              <Icon name="check" class="size-3" />
                            </Show>
                          </span>
                          3. Try a tool or model
                        </div>
                        <span class="text-xs text-muted-foreground">
                          {connected()
                            ? 'Requests are flowing — see them under Records.'
                            : 'Ask your connected agent to search a tool, or call one from Tools & media over MCP. Every request shows up in Records with its cost.'}
                        </span>
                      </A>
                    </div>
                  </CardContent>
                </Card>
              </Show>

              <div class="grid grid-cols-1 gap-4 sm:grid-cols-2 xl:grid-cols-4">
                <StatCard
                  label="Plugins"
                  value={`${s().activePlugins} / ${value().plugins.length}`}
                  sub={
                    s().failedPlugins > 0
                      ? `${s().failedPlugins} need attention`
                      : `${s().activePlugins} active · all healthy`
                  }
                  icon="plug"
                  href="/plugins"
                  accent={s().failedPlugins > 0 ? 'bg-warning/15 text-warning' : 'bg-success/15 text-success'}
                />
                <StatCard
                  label="Models"
                  value={String(s().canonicalModels)}
                  sub={`${value().models.length} rows · ${s().operatorModels} operator prices`}
                  icon="cpu"
                  href="/models"
                  accent="bg-brand/10 text-brand"
                />
                <StatCard
                  label="Tools & media"
                  value={String(value().tools.length)}
                  sub={`${s().operatorTools} operator prices`}
                  icon="wrench"
                  href="/tools"
                  accent="bg-brand/10 text-brand"
                />
                <StatCard
                  label="Aliases"
                  value={String(value().aliases.length)}
                  sub="single-step renames"
                  icon="link"
                  href="/aliases"
                />
                <StatCard
                  label="Requests (latest 500)"
                  value={String(value().records.length)}
                  sub={`${s().ok} ok · ${s().errors} error · ${s().cancelled} cancelled`}
                  icon="history"
                  href="/records"
                  accent={s().errors > 0 ? 'bg-destructive/10 text-destructive' : 'bg-muted text-muted-foreground'}
                />
                <StatCard
                  label="Spend (latest 500)"
                  value={formatUsdFixed(s().totalCost)}
                  sub="sum of cost_usd in loaded records"
                  icon="dollar"
                  accent="bg-success/15 text-success"
                />
                <StatCard
                  label="Tokens (latest 500)"
                  value={`${formatTokens(s().totalTokensIn)} in`}
                  sub={`${formatTokens(s().totalTokensOut)} out`}
                  icon="zap"
                />
                <StatCard
                  label="Avg latency (latest 500)"
                  value={formatMs(s().avgLatency)}
                  sub={`${value().settings.length} settings · ${s().unsavedSettings} required unset`}
                  icon="clock"
                />
              </div>

              <div class="grid grid-cols-1 gap-6 xl:grid-cols-3">
                <Card class="xl:col-span-2">
                  <CardHeader class="flex-row items-center justify-between">
                    <CardTitle>Recent requests</CardTitle>
                    <A href="/records" class="text-sm font-medium text-brand hover:underline">
                      All records →
                    </A>
                  </CardHeader>
                  <CardContent>
                    <Show
                      when={value().records.length > 0}
                      fallback={
                        <EmptyState
                          icon="history"
                          title="No requests yet"
                          description="Records appear here after the router serves a chat, embedding, audio, realtime or MCP tool call."
                        />
                      }
                    >
                      <Table class="border-0 shadow-none">
                        <THead>
                          <TR class="border-0">
                            <TH>Time</TH>
                            <TH>Kind</TH>
                            <TH>Model / entry</TH>
                            <TH>Status</TH>
                            <TH class="text-right">Latency</TH>
                            <TH class="text-right">Cost</TH>
                          </TR>
                        </THead>
                        <TBody>
                          <For each={value().records.slice(0, 8)}>
                            {(record: RecordRow) => (
                              <TR>
                                <TD class="whitespace-nowrap text-muted-foreground">
                                  <A href={`/records/${encodeURIComponent(record.id)}`} class="hover:text-foreground hover:underline">
                                    {formatRelative(record.started_at)}
                                  </A>
                                </TD>
                                <TD>
                                  <Badge color="gray">{record.kind}</Badge>
                                </TD>
                                <TD class="max-w-[220px]">
                                  <div class="truncate font-mono text-xs">
                                    {record.model ?? record.entry ?? '—'}
                                  </div>
                                  <Show when={record.model && record.entry}>
                                    <div class="truncate font-mono text-[11px] text-muted-foreground">
                                      {record.entry}
                                    </div>
                                  </Show>
                                </TD>
                                <TD>
                                  <Badge color={recordStatusColor(record.status)}>{record.status}</Badge>
                                </TD>
                                <TD class="text-right whitespace-nowrap tabular-nums">{formatMs(record.latency_ms)}</TD>
                                <TD class="text-right whitespace-nowrap tabular-nums">{formatUsd(record.cost_usd)}</TD>
                              </TR>
                            )}
                          </For>
                        </TBody>
                      </Table>
                    </Show>
                  </CardContent>
                </Card>

                <div class="flex flex-col gap-6">
                  <Card>
                    <CardHeader class="flex-row items-center justify-between">
                      <CardTitle>Plugins</CardTitle>
                      <A href="/plugins" class="text-sm font-medium text-brand hover:underline">
                        Manage →
                      </A>
                    </CardHeader>
                    <CardContent>
                      <Show
                        when={value().plugins.length > 0}
                        fallback={
                          <EmptyState
                            icon="plug"
                            title="No plugins installed"
                            description="Install a provider module from the Plugins page to add models and tools."
                            action={
                              <A href="/plugins">
                                <Button size="sm">Install a plugin</Button>
                              </A>
                            }
                          />
                        }
                      >
                        <div class="flex flex-col divide-y divide-border">
                          <For each={value().plugins}>
                            {(plugin: Plugin) => (
                              <A
                                href={`/plugins/${encodeURIComponent(plugin.id)}`}
                                class="flex items-center justify-between gap-3 py-2.5 first:pt-0 last:pb-0"
                              >
                                <div class="min-w-0">
                                  <div class="truncate text-sm font-medium">{pluginLabel(plugin)}</div>
                                  <div class="truncate text-xs text-muted-foreground">
                                    {plugin.version ?? 'local'} · {plugin.contract || 'no contract'}
                                  </div>
                                </div>
                                <Badge color={pluginStatusColor(plugin.status)}>{plugin.status}</Badge>
                              </A>
                            )}
                          </For>
                        </div>
                      </Show>
                    </CardContent>
                  </Card>

                  <Card>
                    <CardHeader>
                      <CardTitle>Models by surface</CardTitle>
                    </CardHeader>
                    <CardContent>
                      <Show
                        when={s().surfaceList.length > 0}
                        fallback={<div class="text-sm text-muted-foreground">No models declared yet.</div>}
                      >
                        <div class="flex flex-col gap-2.5">
                          <For each={s().surfaceList}>
                            {([surface, count]) => (
                              <div class="flex items-center gap-3">
                                <div class="w-24 shrink-0 text-xs font-medium text-muted-foreground">{surface}</div>
                                <div class="h-2 flex-1 overflow-hidden rounded-full bg-muted">
                                  <div
                                    class="h-full rounded-full bg-brand"
                                    style={{ width: `${Math.round((count / s().maxSurface) * 100)}%` }}
                                  />
                                </div>
                                <div class="w-8 shrink-0 text-right text-xs tabular-nums">{count}</div>
                              </div>
                            )}
                          </For>
                        </div>
                      </Show>
                    </CardContent>
                  </Card>
                </div>
              </div>
            </div>
          );
        }}
      </Show>
    </div>
  );
}
