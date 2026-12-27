import { A } from '@solidjs/router';
import { For, Show, createResource, createSignal } from 'solid-js';
import { DocsLink } from '../components/DocsLink';
import { PageHeader } from '../components/PageHeader';
import { Badge, Button, Card, CardContent, CardDescription, CardHeader, CardTitle, DataTable, EmptyState, ErrorState, Icon, MetricCard, Spinner, type Column } from '../uikit';
import { adminApi } from '../lib/api';
import { formatCount, formatMs, formatRelative, formatTokens, formatUsd, formatUsdFixed } from '../lib/format';
import { latencySummary, overviewLatencyHint } from '../lib/analytics';
import type { OauthStatus, Plugin, RecordRow } from '../lib/types';
import { pluginLabel } from '../lib/pluginHelp';
import { pluginStatusColor, recordStatusColor } from '../lib/status';

const RECENT_LIMIT = 500;

async function loadOverview() {
  // D299/D336: Tools & media KPIs use the server-side `total` (limit 1) and the
  // operator-price count comes from the server-side `price_source=operator` filter, so
  // both stay correct at 5k+ entries.
  const [plugins, models, tools, operatorTools, aliases, records, settings] = await Promise.all([
    adminApi.plugins.list(),
    adminApi.models.list(),
    adminApi.tools.list({ limit: 1 }),
    adminApi.tools.list({ limit: 1, priceSource: 'operator' }),
    adminApi.aliases.list(),
    adminApi.records.list({ limit: RECENT_LIMIT }),
    adminApi.settings.list(),
  ]);
  const oauthPluginIds = [
    ...new Set(
      settings.items
        .filter((setting) => setting.kind === 'oauth')
        .map((setting) => setting.plugin_id),
    ),
  ];
  const oauth = new Map<string, OauthStatus | null>(
    await Promise.all(
      oauthPluginIds.map(
        async (id) => [id, await adminApi.oauth.status(id).catch(() => null)] as const,
      ),
    ),
  );
  return {
    plugins: plugins.items,
    models: models.items,
    toolsTotal: tools.total,
    operatorTools: operatorTools.total,
    aliases: aliases.items,
    records: records.items,
    settings: settings.items,
    oauth,
  };
}

function Kpi(props: { label: string; value: string; hint?: string; href?: string }) {
  const card = () => <MetricCard label={props.label} value={props.value} hint={props.hint} />;
  return props.href ? (
    <A href={props.href} class="block">
      {card()}
    </A>
  ) : (
    card()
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
    const operatorTools = value.operatorTools;
    const requiredOauth = value.settings.filter((s) => s.required && s.kind === 'oauth');
    const oauthConnected = (pluginId: string) => value.oauth.get(pluginId)?.connected === true;
    const oauthPending = (pluginId: string) =>
      value.oauth.get(pluginId)?.status === 'pending' && !oauthConnected(pluginId);
    const missingKeys = value.settings.filter(
      (s) => s.required && s.kind !== 'oauth' && s.value === null,
    );
    const missingOauth = requiredOauth.filter((s) => !oauthConnected(s.plugin_id));
    const pendingOauth = missingOauth.filter((s) => oauthPending(s.plugin_id));
    const ok = value.records.filter((r) => r.status === 'ok').length;
    const errors = value.records.filter((r) => r.status === 'error').length;
    const cancelled = value.records.filter((r) => r.status === 'cancelled').length;
    const totalCost = value.records.reduce((sum, r) => sum + (r.cost_usd || 0), 0);
    const totalTokensIn = value.records.reduce((sum, r) => sum + (r.tokens_in || 0), 0);
    const totalTokensOut = value.records.reduce((sum, r) => sum + (r.tokens_out || 0), 0);
    const latency = latencySummary(value.records);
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
      latency,
      surfaceList,
      maxSurface,
      canonicalModels: new Set(value.models.map((m) => m.name)).size,
      unsavedKeys: missingKeys.length,
      unsavedOauth: missingOauth.length,
      pendingOauth: pendingOauth.length,
      firstMissingOauthPlugin: missingOauth[0]?.plugin_id ?? null,
      allSettingsSatisfied:
        value.plugins.length > 0 && missingKeys.length === 0 && missingOauth.length === 0,
    };
  };

  const recentColumns: Column<RecordRow>[] = [
    {
      name: 'started_at',
      label: 'Time',
      render: (record) => (
        <A
          href={`/records/${encodeURIComponent(record.id)}`}
          class="text-muted-foreground hover:text-foreground hover:underline"
        >
          {formatRelative(record.started_at)}
        </A>
      ),
    },
    {
      name: 'kind',
      label: 'Kind',
      render: (record) => <Badge color="gray">{record.kind}</Badge>,
    },
    {
      name: 'model',
      label: 'Model / entry',
      render: (record) => (
        <div class="max-w-[220px]">
          <div class="truncate font-mono text-xs">{record.model ?? record.entry ?? '—'}</div>
          <Show when={record.model && record.entry}>
            <div class="truncate font-mono text-[11px] text-muted-foreground">{record.entry}</div>
          </Show>
        </div>
      ),
    },
    {
      name: 'status',
      label: 'Status',
      render: (record) => <Badge color={recordStatusColor(record.status)}>{record.status}</Badge>,
    },
    {
      name: 'latency_ms',
      label: 'Latency',
      align: 'right',
      render: (record) => <span class="tabular-nums">{formatMs(record.latency_ms)}</span>,
    },
    {
      name: 'cost_usd',
      label: 'Cost',
      align: 'right',
      render: (record) => <span class="tabular-nums">{formatUsd(record.cost_usd)}</span>,
    },
  ];

  return (
    <div>
      <PageHeader
        title="Overview"
        description={
          <>
            Router status and quick stats from the live admin API. <DocsLink to="quickstart">60-second quickstart →</DocsLink>
          </>
        }
        actions={
          <>
            <Button to="/connect" size="sm">
              <Icon name="ph:key" />
              Connect a client
            </Button>
            <Button variant="outline" size="sm" loading={refreshing()} onClick={refresh}>
              <Icon name="ph:arrow-clockwise" />
              Refresh
            </Button>
          </>
        }
      />

      <Show when={data.error}>
        <ErrorState error={data.error} onRetry={() => void refetch()} class="mb-6" />
      </Show>

      <Show when={data.loading && !data()}>
        <Spinner class="size-6 text-muted-foreground" text="Loading router state…" />
      </Show>

      <Show when={data()}>
        {(value) => {
          const s = () => stats()!;
          const connected = () => value().records.length > 0;
          const hasKey = () => s().allSettingsSatisfied;
          const onlyOauthMissing = () => s().unsavedKeys === 0 && s().unsavedOauth > 0;
          const missingPlugins = () => value().plugins.filter((plugin) => plugin.missing_settings.length > 0);
          const step2Href = () => {
            if (onlyOauthMissing() && s().firstMissingOauthPlugin) {
              return `/plugins/${encodeURIComponent(s().firstMissingOauthPlugin!)}?tab=settings`;
            }
            const missing = missingPlugins();
            return missing.length === 1
              ? `/plugins/${encodeURIComponent(missing[0]!.id)}?tab=settings`
              : '/plugins';
          };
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
                            <Icon name="ph:check" class="size-3" />
                          </span>
                          1. Start &amp; connect an agent
                        </div>
                        <span class="text-xs text-muted-foreground">
                          The router is started — <code class="text-foreground">atomic-router connect</code>{' '}
                          prints its live URLs and the admin token path. On Connect, pick a client tab (Claude
                          Code, Codex, Cursor, OpenCode, Hermes, Pi, Freehand, the OpenAI SDK or any MCP client)
                          and copy its snippet. <DocsLink to="connect">Connect guide →</DocsLink>
                        </span>
                      </A>
                      <A
                        href={step2Href()}
                        class="flex flex-col gap-1 rounded-lg border border-border bg-background p-3 transition-colors hover:border-brand/50"
                      >
                        <div class="flex items-center gap-2 text-sm font-medium">
                          <span class={stepDone(hasKey())}>
                            <Show when={hasKey()} fallback={<>2</>}>
                              <Icon name="ph:check" class="size-3" />
                            </Show>
                          </span>
                          {value().plugins.length === 0
                            ? '2. Add a provider plugin'
                            : s().unsavedKeys > 0
                              ? '2. Set a provider key'
                              : s().unsavedOauth > 0
                                ? '2. Connect an account'
                                : '2. Set a provider key'}
                        </div>
                        <span class="text-xs text-muted-foreground">
                          {value().plugins.length === 0
                            ? 'Install a provider plugin to add chat models, tools and media entries. The default install ships the AI/ML API plugin; install more providers from Plugins.'
                            : s().unsavedKeys > 0
                              ? `${s().unsavedKeys} required setting${s().unsavedKeys === 1 ? '' : 's'} still unset. Each plugin page says what it does, what it costs and where to get its key.`
                              : s().unsavedOauth > 0
                                ? onlyOauthMissing() && s().pendingOauth > 0 && s().pendingOauth === s().unsavedOauth
                                  ? `${s().pendingOauth} OAuth connection${s().pendingOauth === 1 ? '' : 's'} pending — finish authorizing on the plugin's Settings tab.`
                                  : `${s().unsavedOauth} OAuth connection${s().unsavedOauth === 1 ? '' : 's'} still not connected. Open the plugin's Settings tab and click Connect.`
                                : 'All required plugin keys are set.'}{' '}
                          <DocsLink to="pluginsKeys">Plugins &amp; keys →</DocsLink>
                        </span>
                      </A>
                      <A
                        href={connected() ? '/records' : '/tools'}
                        class="flex flex-col gap-1 rounded-lg border border-border bg-background p-3 transition-colors hover:border-brand/50"
                      >
                        <div class="flex items-center gap-2 text-sm font-medium">
                          <span class={stepDone(connected())}>
                            <Show when={connected()} fallback={<>3</>}>
                              <Icon name="ph:check" class="size-3" />
                            </Show>
                          </span>
                          3. Try a tool or model
                        </div>
                        <span class="text-xs text-muted-foreground">
                          {connected()
                            ? 'Requests are flowing — see them under Records.'
                            : 'Ask your connected agent to search a tool, or call one from Tools & media over MCP. Every request shows up in Records with its cost.'}{' '}
                          <DocsLink to="records">Records &amp; budgets →</DocsLink>
                        </span>
                      </A>
                    </div>
                  </CardContent>
                </Card>
              </Show>

              <div class="grid grid-cols-1 gap-4 sm:grid-cols-2 xl:grid-cols-4">
                <Kpi
                  label="Plugins"
                  value={`${s().activePlugins} / ${value().plugins.length}`}
                  hint={
                    s().failedPlugins > 0
                      ? `${s().failedPlugins} need attention`
                      : `${s().activePlugins} active · all healthy`
                  }
                  href="/plugins"
                />
                <Kpi
                  label="Models"
                  value={String(s().canonicalModels)}
                  hint={`${value().models.length} rows · ${s().operatorModels} operator prices`}
                  href="/models"
                />
                <Kpi
                  label="Tools & media"
                  value={String(value().toolsTotal)}
                  hint={`${s().operatorTools} operator prices`}
                  href="/tools"
                />
                <Kpi label="Aliases" value={String(value().aliases.length)} hint="single-step renames" href="/aliases" />
                <Kpi
                  label="Requests (latest 500)"
                  value={String(value().records.length)}
                  hint={`${s().ok} ok · ${formatCount(s().errors, 'error')} · ${s().cancelled} cancelled`}
                  href="/records"
                />
                <Kpi
                  label="Spend (latest 500)"
                  value={formatUsdFixed(s().totalCost)}
                  hint="sum of cost_usd in loaded records"
                />
                <Kpi
                  label="Tokens (latest 500)"
                  value={`${formatTokens(s().totalTokensIn)} in`}
                  hint={`${formatTokens(s().totalTokensOut)} out`}
                />
                <Kpi
                  label="Avg latency (latest 500)"
                  value={s().latency.avg != null ? formatMs(s().latency.avg) : '—'}
                  hint={overviewLatencyHint(s().latency)}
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
                          icon="ph:clock-counter-clockwise"
                          title="No requests yet"
                          description="Records appear here after the router serves a chat, embedding, audio, realtime or MCP tool call."
                        />
                      }
                    >
                      <DataTable
                        columns={recentColumns}
                        data={value().records.slice(0, 8)}
                        rowKey={(record) => record.id}
                      />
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
                            icon="ph:plug"
                            title="No plugins installed"
                            description="Install a provider module from the Plugins page to add models and tools."
                            action={
                              <Button to="/plugins" size="sm">
                                Install a plugin
                              </Button>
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
