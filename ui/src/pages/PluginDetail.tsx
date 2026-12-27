import { A, useNavigate, useParams, useSearchParams } from '@solidjs/router';
import { For, Show, createEffect, createMemo, createResource, createSignal, onCleanup } from 'solid-js';
import { DependencyBadges } from '../components/DependencyBadges';
import { DocsLink } from '../components/DocsLink';
import { HelpHint } from '../components/HelpHint';
import { OauthSettingControl } from '../components/OauthSettingControl';
import { PageHeader } from '../components/PageHeader';
import { PluginHelpCard } from '../components/PluginHelpCard';
import { RemovePluginDialog } from '../components/RemovePluginDialog';
import { SettingEditorDialog } from '../components/SettingEditor';
import { Badge, Button, Card, CardContent, CardHeader, CardTitle, Copy, DataTable, EmptyState, ErrorState, Icon, Spinner, Tabs, Toggle, type Column } from '../uikit';
import { adminApi, errorDependents, errorText } from '../lib/api';
import { formatPrice, formatRelative, formatTimestamp, formatTtl, prettyJson } from '../lib/format';
import { pluginHelp, pluginLabel } from '../lib/pluginHelp';
import { isKeySetting } from '../lib/settings';
import { oauthCatalog, oauthSettingNames as oauthNamesOf, surfaceColor } from '../lib/status';
import { toast } from '../lib/toast';
import { pluginUpdateReason, pluginUpdateSupported } from '../lib/update';
import type { DescriptorEntry, DescriptorModel, DescriptorSkill, OauthStatus, Setting } from '../lib/types';
import {
  SYNC_POLL_MS,
  catalogCountsLabel,
  catalogState,
  needsSettingsMessage,
  pluginDependents,
  pluginStatusColor,
  refreshTooltip,
} from '../lib/status';

const DETAIL_TABS = ['models', 'entries', 'skills', 'settings', 'descriptor'] as const;
const ENTRIES_PAGE_SIZE = 100;
type DetailTab = (typeof DETAIL_TABS)[number];

function InfoRow(props: { label: string; children: any; mono?: boolean; title?: string }) {
  return (
    <div class="flex flex-col gap-0.5 border-b border-border py-2.5 last:border-0 sm:flex-row sm:items-start sm:gap-4">
      <div class="w-36 shrink-0 text-xs font-medium tracking-wide text-muted-foreground uppercase">{props.label}</div>
      <div class={`min-w-0 flex-1 break-all text-sm ${props.mono ? 'font-mono text-xs' : ''}`}>{props.children}</div>
    </div>
  );
}

function Panel(props: { tab: DetailTab; children: any }) {
  return (
    <div id={`plugin-tabs-panel-${props.tab}`} role="tabpanel" aria-labelledby={`plugin-tabs-tab-${props.tab}`}>
      {props.children}
    </div>
  );
}

export function PluginDetail() {
  const params = useParams();
  const navigate = useNavigate();
  const [searchParams, setSearchParams] = useSearchParams<{ tab?: string }>();
  // @solidjs/router keeps the path param percent-encoded; the admin API expects the raw id
  // (it percent-decodes path segments once itself).
  const pluginId = () => decodeURIComponent(params.id ?? '');
  const [reveal, setReveal] = createSignal(false);
  const [busy, setBusy] = createSignal(false);
  const [updating, setUpdating] = createSignal(false);
  const [removeOpen, setRemoveOpen] = createSignal(false);
  const [removeDependents, setRemoveDependents] = createSignal<string[]>([]);
  const [removeError, setRemoveError] = createSignal<Error | null>(null);
  const [editing, setEditing] = createSignal<Setting | null>(null);
  const [editorOpen, setEditorOpen] = createSignal(false);
  const [entriesPage, setEntriesPage] = createSignal(1);
  // D336: live OAuth connection status reported by the OAuth card — oauth settings are
  // connection state, not a missing key.
  const [oauthStatus, setOauthStatus] = createSignal<OauthStatus | null>(null);

  const [data, { refetch }] = createResource(
    () => ({ id: pluginId(), reveal: reveal() }),
    async ({ id, reveal: showSecrets }) => {
      const [detail, settings] = await Promise.all([
        // D299: the summary descriptor omits entry schemas and skill file contents.
        adminApi.plugins.get(id, 'summary'),
        adminApi.settings
          .list(id, showSecrets)
          .then((r) => r.items)
          .catch(() => [] as Setting[]),
      ]);
      return { ...detail, settingRows: settings };
    },
  );
  // D299: the full descriptor is fetched lazily on the Descriptor tab (or on demand from
  // Skills) and cached for the rest of the visit.
  const [fullWanted, setFullWanted] = createSignal(false);
  const [fullDetail, { refetch: refetchFull }] = createResource(
    () => (fullWanted() ? pluginId() : null),
    (id) => adminApi.plugins.get(id, 'full'),
  );
  const loadFullDescriptor = () => {
    if (!fullWanted()) setFullWanted(true);
    else if (!fullDetail()) void refetchFull();
  };

  // Tab state lives in `?tab=` (D275): default is `settings` when a required setting is
  // missing, otherwise `models`; clicking a tab writes it back to the URL.
  const paramTab = (): DetailTab | null => {
    const value = typeof searchParams.tab === 'string' ? searchParams.tab : null;
    return value && (DETAIL_TABS as readonly string[]).includes(value) ? (value as DetailTab) : null;
  };
  const defaultTab = (): DetailTab => ((data()?.plugin.missing_settings.length ?? 0) > 0 ? 'settings' : 'models');
  const tab = () => paramTab() ?? defaultTab();
  const setTab = (value: string) => setSearchParams({ tab: value }, { replace: true });

  // D299: opening the Descriptor tab requests the full descriptor once.
  createEffect(() => {
    if (tab() === 'descriptor') setFullWanted(true);
  });

  const oauth = () =>
    oauthCatalog(oauthNamesOf(data()?.settingRows ?? []), oauthStatus());
  const syncState = () => {
    const plugin = data()?.plugin;
    return plugin ? catalogState(plugin, oauth()) : null;
  };
  const syncing = () => syncState() === 'syncing';
  const syncActive = () => busy() || syncing();
  const [elapsed, setElapsed] = createSignal(0);

  // Elapsed-seconds feedback while a sync runs (D186).
  createEffect(() => {
    if (!syncActive()) {
      setElapsed(0);
      return;
    }
    const started = Date.now();
    setElapsed(0);
    const timer = window.setInterval(() => setElapsed(Math.floor((Date.now() - started) / 1000)), 1000);
    onCleanup(() => window.clearInterval(timer));
  });

  // Poll while the background sync is running so "Syncing…" turns into counts (D186).
  createEffect(() => {
    if (!syncing()) return;
    const timer = window.setInterval(() => void refetch(), SYNC_POLL_MS);
    onCleanup(() => window.clearInterval(timer));
  });

  const refresh = async () => {
    const id = pluginId();
    if (!id) return;
    setBusy(true);
    try {
      const updated = await adminApi.plugins.refresh(id);
      if (updated.status === 'error') toast.info(`Describe failed: ${updated.status_error ?? 'error'}`);
      else if (updated.sync_error) toast.error(`Sync failed: ${updated.sync_error}`);
      else toast.success('Plugin refreshed');
      await refetch();
      if (fullWanted()) void refetchFull();
    } catch (err) {
      toast.error(errorText(err));
      await refetch();
    } finally {
      setBusy(false);
    }
  };

  const updatePlugin = async () => {
    const id = pluginId();
    if (!id) return;
    setUpdating(true);
    try {
      const updated = await adminApi.plugins.update(id);
      toast.success(`Updated to ${updated.version ?? 'the new version'}`);
      await refetch();
      if (fullWanted()) void refetchFull();
    } catch (err) {
      toast.error(errorText(err));
    } finally {
      setUpdating(false);
    }
  };

  const openRemove = async () => {
    const plugin = data()?.plugin;
    if (!plugin) return;
    setRemoveError(null);
    try {
      const list = (await adminApi.plugins.list()).items;
      setRemoveDependents(pluginDependents(plugin, list));
    } catch {
      setRemoveDependents([]);
    }
    setRemoveOpen(true);
  };

  const remove = async (force: boolean) => {
    const id = pluginId();
    if (!id) return;
    setBusy(true);
    setRemoveError(null);
    try {
      await adminApi.plugins.remove(id, force);
      toast.success('Plugin removed');
      navigate('/plugins');
    } catch (err) {
      const dependents = errorDependents(err);
      if (dependents.length > 0) setRemoveDependents(dependents);
      else toast.error(errorText(err));
      setRemoveError(err instanceof Error ? err : new Error(errorText(err)));
    } finally {
      setBusy(false);
    }
  };

  const currentHelp = () => {
    const plugin = data()?.plugin;
    return plugin ? pluginHelp(plugin) : null;
  };

  const openSetting = (setting: Setting) => {
    setEditing(setting);
    setEditorOpen(true);
  };

  const modelColumns: Column<DescriptorModel>[] = [
    {
      name: 'declared_name',
      label: 'Declared name',
      render: (model) => <span class="font-mono text-xs">{model.declared_name}</span>,
    },
    {
      name: 'surface',
      label: 'Surface',
      render: (model) => <Badge color={surfaceColor(model.surface)}>{model.surface}</Badge>,
    },
    {
      name: 'capabilities',
      label: 'Capabilities',
      render: (model) => (
        <div class="flex flex-wrap gap-1">
          <For each={model.capabilities ?? []}>{(capability) => <Badge color="gray">{capability}</Badge>}</For>
        </div>
      ),
    },
    {
      name: 'price',
      label: 'Plugin price',
      render: (model) => <span class="text-xs text-muted-foreground">{formatPrice(model.price)}</span>,
    },
  ];

  const entryColumns: Column<DescriptorEntry>[] = [
    {
      name: 'name',
      label: 'Name',
      render: (entry) => <span class="font-mono text-xs">{entry.manifest?.name}</span>,
    },
    {
      name: 'kind',
      label: 'Kind',
      render: (entry) => <Badge color={entry.kind === 'media' ? 'amber' : 'brand'}>{entry.kind}</Badge>,
    },
    {
      name: 'description',
      label: 'Description',
      render: (entry) => (
        <span class="block max-w-[420px] text-sm whitespace-normal text-muted-foreground">
          {entry.manifest?.description}
        </span>
      ),
    },
    {
      name: 'tags',
      label: 'Tags',
      render: (entry) => (
        <div class="flex flex-wrap gap-1">
          <For each={entry.manifest?.tags ?? []}>{(tag) => <Badge color="gray">{tag}</Badge>}</For>
        </div>
      ),
    },
    {
      name: 'price',
      label: 'Price',
      render: (entry) => <span class="text-xs text-muted-foreground">{formatPrice(entry.manifest?.price)}</span>,
    },
  ];

  const kindColor = (kind: string) => (kind === 'secret' || kind === 'oauth' ? 'amber' : 'gray');

  const settingColumns: Column<Setting>[] = [
    {
      name: 'name',
      label: 'Name',
      render: (setting) => <span class="font-mono text-xs">{setting.name}</span>,
    },
    {
      name: 'kind',
      label: 'Kind',
      render: (setting) => <Badge color={kindColor(setting.kind)}>{setting.kind}</Badge>,
    },
    {
      name: 'required',
      label: 'Required',
      render: (setting) => (setting.required ? 'yes' : 'no'),
    },
    {
      name: 'value',
      label: 'Value',
      render: (setting) => (
        <span class="block max-w-[240px] truncate font-mono text-xs">
          {setting.value === null ? <span class="text-muted-foreground">unset</span> : setting.value}
        </span>
      ),
    },
    {
      name: 'default',
      label: 'Default',
      render: (setting) => (
        <span class="block max-w-[180px] truncate font-mono text-xs text-muted-foreground">
          {setting.default ?? '—'}
        </span>
      ),
    },
    {
      name: 'description',
      label: 'Description',
      render: (setting) => (
        <span class="block max-w-[280px] text-xs whitespace-normal text-muted-foreground">
          {setting.description ?? '—'}
          <Show when={isKeySetting(setting) && currentHelp()}>
            {(value) => (
              <span class="mt-1 block">
                <Show
                  when={value().keyUrl}
                  fallback={<span>Get the key: {value().keyHelp}</span>}
                >
                  <a
                    href={value().keyUrl}
                    target="_blank"
                    rel="noreferrer noopener"
                    class="inline-flex items-center gap-1 font-medium text-brand hover:underline"
                  >
                    Get the key: {value().keyHelp}
                    <Icon name="ph:arrow-square-out" class="size-3" />
                  </a>
                </Show>
              </span>
            )}
          </Show>
        </span>
      ),
    },
  ];

  return (
    <div>
      <A href="/plugins" class="mb-3 inline-flex items-center gap-1.5 text-sm text-muted-foreground hover:text-foreground">
        <Icon name="ph:arrow-left" class="size-4" />
        Plugins
      </A>

      <Show when={data.error}>
        <ErrorState error={data.error} onRetry={() => void refetch()} class="mb-4" />
      </Show>

      <Show when={data.loading && !data()}>
        <Spinner class="size-6 text-muted-foreground" text="Loading plugin…" />
      </Show>

      <Show when={data()}>
        {(detail) => {
          const plugin = () => detail().plugin;
          const descriptor = () => detail().descriptor;
          const models = () => descriptor()?.models ?? [];
          const entries = () => descriptor()?.entries ?? [];
          // Skill file contents live only in the full descriptor (D299).
          const skills = () =>
            fullDetail()?.descriptor ? (fullDetail()!.descriptor!.skills ?? []) : (descriptor()?.skills ?? []);
          const settingRows = () => detail().settingRows;
          const oauthSettings = () => settingRows().filter((setting) => setting.kind === 'oauth');
          const oauthOnlyMissing = () => {
            const names = oauthSettings().map((setting) => setting.name);
            return names.length > 0 && plugin().missing_settings.every((name) => names.includes(name));
          };
          // D307: key the OAuth cards on the setting name (a primitive), so a refetch that
          // returns fresh setting objects never disposes/recreates <OauthSettingControl>.
          const oauthSettingNames = createMemo(() => oauthSettings().map((setting) => setting.name));
          const plainSettings = () => settingRows().filter((setting) => setting.kind !== 'oauth');
          const entriesPageCount = () => Math.max(1, Math.ceil(entries().length / ENTRIES_PAGE_SIZE));
          const entriesPageSafe = () => Math.min(Math.max(1, entriesPage()), entriesPageCount());
          const pagedEntries = () => {
            const page = entriesPageSafe();
            return entries().slice((page - 1) * ENTRIES_PAGE_SIZE, page * ENTRIES_PAGE_SIZE);
          };
          const fullDescriptor = () => fullDetail()?.descriptor ?? null;
          const help = () => pluginHelp(plugin());
          const update = () => plugin().update;
          return (
            <>
              <PageHeader
                title={pluginLabel(plugin())}
                eyebrow={
                  <div class="mb-1 flex flex-wrap items-center gap-2">
                    <Badge color={pluginStatusColor(plugin().status)}>{plugin().status}</Badge>
                    <Badge color={plugin().source === 'github' ? 'blue' : 'gray'}>{plugin().source}</Badge>
                    <span class="font-mono text-xs text-muted-foreground">{plugin().id}</span>
                    <Copy value={plugin().id} label="Copy plugin id" />
                  </div>
                }
                description={
                  <>
                    <Show when={help()}>
                      {(value) => <div class="text-foreground">{value().purpose}</div>}
                    </Show>
                    <div class="font-mono text-xs">{plugin().plugin_key}</div>
                  </>
                }
                actions={
                  <>
                    <Show when={pluginUpdateSupported(update())}>
                      <Button size="sm" loading={updating()} onClick={() => void updatePlugin()}>
                        <Icon name="ph:arrow-fat-up" />
                        Update to {update()?.version}
                      </Button>
                    </Show>
                    <Button
                      variant="outline"
                      size="sm"
                      loading={syncActive()}
                      onClick={() => void refresh()}
                      title={refreshTooltip(plugin())}
                    >
                      <Icon name="ph:arrow-clockwise" />
                      {plugin().catalog_ttl_s > 0 ? 'Sync now' : 'Refresh'}
                    </Button>
                    <Button variant="danger" size="sm" onClick={() => void openRemove()}>
                      <Icon name="ph:trash" />
                      Remove
                    </Button>
                  </>
                }
              />

              <Show when={help()}>{(value) => <PluginHelpCard help={value()} />}</Show>

              <Show when={plugin().status_error}>
                <div class="mb-4 flex items-start gap-2 rounded-xl border border-destructive/40 bg-destructive/5 px-4 py-3 text-sm">
                  <Icon name="ph:warning" class="mt-0.5 size-4 text-destructive" />
                  <div>
                    <div class="font-semibold text-destructive">Status error</div>
                    <div class="mt-0.5 break-words text-foreground">{plugin().status_error}</div>
                  </div>
                </div>
              </Show>

              <Show when={update()}>
                {(value) => (
                  <div
                    class={`mb-4 flex flex-wrap items-center gap-3 rounded-xl border px-4 py-3 text-sm ${
                      pluginUpdateSupported(value())
                        ? 'border-brand/40 bg-brand/5'
                        : 'border-warning/40 bg-warning/10'
                    }`}
                  >
                    <Show
                      when={pluginUpdateSupported(value())}
                      fallback={
                        <>
                          <Icon name="ph:warning" class="size-4 shrink-0 text-warning" />
                          <div class="min-w-0 flex-1">
                            <div class="font-semibold text-foreground">
                              Update {value().version} is not compatible
                            </div>
                            <div class="mt-0.5 text-muted-foreground">
                              {pluginUpdateReason(value())} (running router {value().requires_router ? `≥ ${value().requires_router}` : ''})
                              {value().contract ? ` · update contract ${value().contract}` : ''}
                            </div>
                          </div>
                        </>
                      }
                    >
                      <Icon name="ph:arrow-fat-up" class="size-4 shrink-0 text-brand" />
                      <div class="min-w-0 flex-1">
                        <div class="font-semibold text-foreground">
                          Update available: {plugin().version ?? '—'} → {value().version}
                        </div>
                        <div class="mt-0.5 text-xs text-muted-foreground">
                          {value().origin === 'registry' ? `from ${value().registry}` : 'from GitHub releases'} ·
                          contract {value().contract ?? '—'}
                          <Show when={value().sha256}> · sha256 {value().sha256!.slice(0, 16)}…</Show>. Settings,
                          operator prices and data are preserved.
                        </div>
                      </div>
                      <Button size="sm" loading={updating()} onClick={() => void updatePlugin()}>
                        Update plugin
                      </Button>
                    </Show>
                    <DocsLink to="pluginUpdates">Plugin updates →</DocsLink>
                    <DocsLink to="installUpdateRemove">Install, update, remove →</DocsLink>
                  </div>
                )}
              </Show>

              <Show when={syncState() === 'needs-settings'}>
                <div class="mb-4 flex flex-wrap items-center gap-3 rounded-xl border border-warning/40 bg-warning/10 px-4 py-3 text-sm">
                  <Icon name="ph:warning" class="size-4 shrink-0 text-warning" />
                  <div class="min-w-0 flex-1">
                    <div class="font-semibold text-foreground">{needsSettingsMessage(plugin(), oauth())}</div>
                    <Show
                      when={oauthOnlyMissing()}
                      fallback={
                        <div class="mt-0.5 text-muted-foreground">
                          Required settings unset:{' '}
                          <span class="font-mono">{plugin().missing_settings.join(', ')}</span>. Only the static
                          baseline is in the catalog until they are set.{' '}
                          <DocsLink to="catalogs">Dynamic catalogs &amp; sync →</DocsLink>
                        </div>
                      }
                    >
                      <div class="mt-0.5 text-muted-foreground">
                        <span class="font-mono">{plugin().missing_settings.join(', ')}</span> is an OAuth connection:
                        the catalog syncs without it but stays empty until you connect an account on the Settings
                        tab. <DocsLink to="oauth">OAuth connections →</DocsLink>
                      </div>
                    </Show>
                  </div>
                  <Button size="sm" onClick={() => setTab('settings')}>
                    <Icon name="ph:sliders-horizontal" />
                    {oauthOnlyMissing() ? 'Connect account' : 'Open settings'}
                  </Button>
                </div>
              </Show>

              <Show when={syncActive()}>
                <div class="mb-4 flex items-start gap-2 rounded-xl border border-brand/40 bg-brand/5 px-4 py-3 text-sm">
                  <Spinner class="mt-0.5 size-4 shrink-0 text-brand" />
                  <div>
                    <div class="font-semibold text-brand">
                      Syncing catalog…{elapsed() > 0 ? ` ${elapsed()}s` : ''}
                    </div>
                    <div class="mt-0.5 text-muted-foreground">
                      Sync now runs <code>sync()</code> then <code>describe()</code> in the background (aimlapi ~10
                      min, fal ~17 min cold, monid first sync ~43 min budget-sliced; warm syncs are faster); this
                      page refreshes automatically.{' '}
                      <DocsLink to="catalogs">Dynamic catalogs &amp; sync →</DocsLink>
                    </div>
                  </div>
                </div>
              </Show>

              <Show when={plugin().sync_error}>
                <div class="mb-4 flex items-start gap-2 rounded-xl border border-warning/40 bg-warning/10 px-4 py-3 text-sm">
                  <Icon name="ph:warning" class="mt-0.5 size-4 text-warning" />
                  <div>
                    <div class="font-semibold text-warning">Sync error</div>
                    <div class="mt-0.5 break-words text-foreground">{plugin().sync_error}</div>
                  </div>
                </div>
              </Show>

              <details class="mb-6 rounded-xl border border-border bg-card">
                <summary class="cursor-pointer px-4 py-3 text-sm font-semibold text-foreground select-none">
                  Technical details
                </summary>
                <div class="border-t border-border p-4">
                  <div class="mb-3 flex flex-wrap gap-3">
                    <DocsLink to="pluginsCaveats">Trust &amp; sandbox →</DocsLink>
                    <DocsLink to="providerContract">Provider contract →</DocsLink>
                  </div>
                  <div class="grid grid-cols-1 gap-x-8 lg:grid-cols-2">
                    <div>
                      <InfoRow label="Plugin key" mono>{plugin().plugin_key}</InfoRow>
                      <InfoRow label="Slug" mono>{plugin().slug}</InfoRow>
                      <InfoRow label="Source ref" mono>{plugin().source_ref}</InfoRow>
                      <InfoRow label="Version">
                        {plugin().version ?? '— (local)'}
                        <Show when={update()}>
                          {(value) => (
                            <span class="ml-2 text-xs text-muted-foreground">
                              update {value().version} {value().compatible ? 'available' : 'incompatible'}
                            </span>
                          )}
                        </Show>
                      </InfoRow>
                      <InfoRow label="Contract" mono>{plugin().contract || '—'}</InfoRow>
                      <InfoRow label="Dependencies">
                        <Show
                          when={plugin().dependencies.length > 0}
                          fallback={<span class="text-muted-foreground">none</span>}
                        >
                          <DependencyBadges
                            dependencies={plugin().dependencies}
                            missing={plugin().missing_dependencies}
                          />
                        </Show>
                      </InfoRow>
                    </div>
                    <div>
                      <InfoRow label="SHA-256" mono>
                        <span class="inline-flex items-center gap-1">
                          <span class="break-all">{plugin().sha256}</span>
                          <Copy value={plugin().sha256} label="Copy sha256" />
                        </span>
                      </InfoRow>
                      <InfoRow label="Hosts">
                        <Show
                          when={plugin().hosts.length > 0}
                          fallback={<span class="text-muted-foreground">none</span>}
                        >
                          <div class="flex flex-wrap gap-1.5">
                            <For each={plugin().hosts}>{(host) => <Badge color="gray">{host}</Badge>}</For>
                          </div>
                        </Show>
                      </InfoRow>
                      <InfoRow label="Installed" title={formatTimestamp(plugin().installed_at)}>
                        {formatTimestamp(plugin().installed_at)}{' '}
                        <span class="text-muted-foreground">({formatRelative(plugin().installed_at)})</span>
                      </InfoRow>
                      <InfoRow label="Updated">
                        {formatTimestamp(plugin().updated_at)}{' '}
                        <span class="text-muted-foreground">({formatRelative(plugin().updated_at)})</span>
                      </InfoRow>
                      <InfoRow label="Described">
                        {plugin().described_at ? formatTimestamp(plugin().described_at) : '—'}
                      </InfoRow>
                      <InfoRow label="Catalog">
                        <Show
                          when={plugin().catalog_ttl_s > 0}
                          fallback={<span class="text-muted-foreground">static (no sync)</span>}
                        >
                          <Badge color="blue">dynamic</Badge>{' '}
                          <span class="text-muted-foreground">
                            TTL {formatTtl(plugin().catalog_ttl_s)} ({plugin().catalog_ttl_s} s)
                          </span>
                        </Show>
                        <div class="mt-0.5 text-xs text-muted-foreground">{catalogCountsLabel(plugin())}</div>
                      </InfoRow>
                      <InfoRow label="Last sync">
                        <Show
                          when={plugin().catalog_ttl_s > 0}
                          fallback={<span class="text-muted-foreground">—</span>}
                        >
                          <Show when={plugin().synced_at} fallback={<span class="text-muted-foreground">never</span>}>
                            {formatTimestamp(plugin().synced_at)}{' '}
                            <span class="text-muted-foreground">({formatRelative(plugin().synced_at)})</span>
                          </Show>
                        </Show>
                      </InfoRow>
                      <InfoRow label="Missing settings">
                        <Show
                          when={plugin().missing_settings.length > 0}
                          fallback={<span class="text-muted-foreground">none</span>}
                        >
                          <span class="font-mono text-xs text-warning">
                            {plugin().missing_settings.join(', ')}
                          </span>
                        </Show>
                      </InfoRow>
                      <InfoRow label="Sync error">
                        <Show
                          when={plugin().sync_error}
                          fallback={<span class="text-muted-foreground">none</span>}
                        >
                          <span class="break-words text-destructive">{plugin().sync_error}</span>
                        </Show>
                      </InfoRow>
                    </div>
                  </div>
                </div>
              </details>

              <Tabs
                idPrefix="plugin-tabs"
                ariaLabel="Plugin sections"
                class="mb-5"
                value={tab()}
                onChange={setTab}
                tabs={[
                  { label: 'Models', value: 'models', count: models().length },
                  { label: 'Tools & media', value: 'entries', count: entries().length },
                  { label: 'Skills', value: 'skills', count: skills().length },
                  { label: 'Settings', value: 'settings', count: settingRows().length || detail().settings.length },
                  { label: 'Descriptor', value: 'descriptor' },
                ]}
              />

              <Show when={tab() === 'models'}>
                <Panel tab="models">
                  <div class="mb-3">
                    <DocsLink to="models">Models &amp; surfaces →</DocsLink>
                  </div>
                  <Show
                    when={models().length > 0}
                    fallback={
                      <EmptyState
                        icon="ph:cpu"
                        title="No models in the descriptor"
                        description={
                          descriptor() === null
                            ? 'The plugin is incompatible, so there is no descriptor to show.'
                            : 'This plugin declares no standardized-surface models.'
                        }
                      />
                    }
                  >
                    <DataTable columns={modelColumns} data={models()} rowKey={(model) => `${model.surface}:${model.declared_name}`} />
                  </Show>
                </Panel>
              </Show>

              <Show when={tab() === 'entries'}>
                <Panel tab="entries">
                  <div class="mb-3">
                    <DocsLink to="tools">Tools &amp; media →</DocsLink>
                  </div>
                  <Show
                    when={entries().length > 0}
                    fallback={
                      <EmptyState
                        icon="ph:wrench"
                        title="No tools or media entries"
                        description="Opaque entries declared by this plugin's descriptor show up here."
                      />
                    }
                  >
                    <Show when={entries().length > ENTRIES_PAGE_SIZE}>
                      <div class="mb-3 flex flex-wrap items-center justify-between gap-2 text-xs text-muted-foreground">
                        <span>
                          Showing {(entriesPageSafe() - 1) * ENTRIES_PAGE_SIZE + 1}–
                          {Math.min(entriesPageSafe() * ENTRIES_PAGE_SIZE, entries().length)} of {entries().length} entries
                        </span>
                        <div class="flex items-center gap-2">
                          <Button
                            variant="outline"
                            size="xs"
                            disabled={entriesPageSafe() <= 1}
                            onClick={() => setEntriesPage(entriesPageSafe() - 1)}
                          >
                            Previous
                          </Button>
                          <span>
                            Page {entriesPageSafe()} of {entriesPageCount()}
                          </span>
                          <Button
                            variant="outline"
                            size="xs"
                            disabled={entriesPageSafe() >= entriesPageCount()}
                            onClick={() => setEntriesPage(entriesPageSafe() + 1)}
                          >
                            Next
                          </Button>
                        </div>
                      </div>
                    </Show>
                    <DataTable columns={entryColumns} data={pagedEntries()} rowKey={(entry) => `${entry.kind}:${entry.manifest?.name ?? ''}`} />
                  </Show>
                </Panel>
              </Show>

              <Show when={tab() === 'skills'}>
                <Panel tab="skills">
                  <div class="mb-3 flex flex-wrap items-center justify-between gap-2">
                    <DocsLink to="agents">Agent skills →</DocsLink>
                    <Show when={!fullDetail()}>
                      <Button
                        variant="outline"
                        size="xs"
                        loading={fullDetail.loading}
                        onClick={() => loadFullDescriptor()}
                      >
                        Load full skill files
                      </Button>
                    </Show>
                  </div>
                  <Show
                    when={skills().length > 0}
                    fallback={
                      <EmptyState
                        icon="ph:book-open"
                        title="No skills bundled"
                        description="Skills are served over MCP at skill://<owner>/<skill>/SKILL.md."
                      />
                    }
                  >
                    <div class="flex flex-col gap-4">
                      <For each={skills()}>
                        {(skill: DescriptorSkill) => (
                          <Card>
                            <CardHeader>
                              <div class="flex flex-wrap items-center gap-2">
                                <CardTitle>{skill.name}</CardTitle>
                                <Badge color="gray">{skill.files?.length ?? 0} files</Badge>
                              </div>
                              <p class="text-sm text-muted-foreground">{skill.description}</p>
                            </CardHeader>
                            <CardContent>
                              <div class="flex flex-col gap-3">
                                <For each={skill.files ?? []}>
                                  {(file) => (
                                    <details class="rounded-lg border border-border bg-muted/30">
                                      <summary class="cursor-pointer px-3 py-2 font-mono text-xs">
                                        {file.path} · {(file.contents ?? '').length} chars
                                      </summary>
                                      <Show
                                        when={file.contents}
                                        fallback={
                                          <div class="border-t border-border p-3 text-xs text-muted-foreground">
                                            File contents load with the full descriptor — click “Load full skill
                                            files”.
                                          </div>
                                        }
                                      >
                                        <pre class="custom-scrollbar max-h-80 overflow-auto border-t border-border p-3 text-xs whitespace-pre-wrap">
                                          {file.contents}
                                        </pre>
                                      </Show>
                                    </details>
                                  )}
                                </For>
                              </div>
                            </CardContent>
                          </Card>
                        )}
                      </For>
                    </div>
                  </Show>
                </Panel>
              </Show>

              <Show when={tab() === 'settings'}>
                <Panel tab="settings">
                  <div class="mb-3 flex flex-wrap items-center justify-between gap-3">
                    <div class="flex items-center gap-2">
                      <Toggle checked={reveal()} onCheckedChange={setReveal} alt="Reveal secrets" />
                      <span class="text-sm">Reveal secrets</span>
                      <HelpHint label="What does reveal secrets do?">
                        Secret values stay masked as •••• unless this is on; the settings call then asks for
                        reveal=true. OAuth tokens are never returned.
                      </HelpHint>
                    </div>
                    <div class="flex flex-wrap gap-3">
                      <DocsLink to="settingsKeys">Settings &amp; keys →</DocsLink>
                      <DocsLink to="keysNeeded">Keys needed →</DocsLink>
                      <DocsLink to="oauthSettings">OAuth settings →</DocsLink>
                    </div>
                  </div>
                  <Show
                    when={settingRows().length > 0}
                    fallback={
                      <EmptyState
                        icon="ph:sliders-horizontal"
                        title="No settings declared"
                        description="The plugin's descriptor declares no settings."
                      />
                    }
                  >
                    <For each={oauthSettingNames()}>
                      {(name) => {
                        const setting = () => oauthSettings().find((item) => item.name === name)!;
                        return (
                          <Card class="mb-4">
                            <CardHeader>
                              <div class="flex flex-wrap items-center gap-2">
                                <CardTitle class="font-mono text-base">{setting().name}</CardTitle>
                                <Badge color="amber">oauth</Badge>
                                <Show when={setting().required}>
                                  <Badge color="blue">required</Badge>
                                </Show>
                              </div>
                              <Show when={setting().description}>
                                <p class="text-sm text-muted-foreground">{setting().description}</p>
                              </Show>
                            </CardHeader>
                            <CardContent>
                              <OauthSettingControl
                                pluginId={pluginId()}
                                onChanged={() => void refetch()}
                                onStatus={setOauthStatus}
                              />
                            </CardContent>
                          </Card>
                        );
                      }}
                    </For>
                    <Show when={plainSettings().length > 0}>
                      <DataTable
                        columns={settingColumns}
                        data={plainSettings()}
                        rowKey={(setting) => setting.name}
                        actions={(setting) => (
                          <Button variant="outline" size="xs" onClick={() => openSetting(setting)}>
                            <Icon name="ph:pencil-simple" />
                            Edit
                          </Button>
                        )}
                      />
                    </Show>
                  </Show>
                </Panel>
              </Show>

              <Show when={tab() === 'descriptor'}>
                <Panel tab="descriptor">
                  <div class="mb-3">
                    <DocsLink to="providerContract">Provider contract →</DocsLink>
                  </div>
                  <Show
                    when={!fullDetail.loading}
                    fallback={<Spinner class="size-5 text-muted-foreground" text="Loading full descriptor…" />}
                  >
                    <Show
                      when={fullDescriptor()}
                      fallback={
                        <EmptyState
                          icon="ph:package"
                          title="No descriptor"
                          description="Incompatible plugins store no descriptor (descriptor is null)."
                        />
                      }
                    >
                      {(full) => (
                        <pre class="custom-scrollbar max-h-[560px] overflow-auto rounded-xl border border-border bg-card p-4 font-mono text-xs">
                          {prettyJson(full())}
                        </pre>
                      )}
                    </Show>
                  </Show>
                </Panel>
              </Show>

              <SettingEditorDialog
                open={editorOpen()}
                setting={editing()}
                onClose={() => setEditorOpen(false)}
                onSave={(value) => {
                  const current = editing();
                  if (!current) throw new Error('no setting selected');
                  return adminApi.settings.set(current.plugin_id, current.name, value);
                }}
                onSaved={(updated) => {
                  if (plugin().catalog_ttl_s > 0) {
                    toast.info(`Saved ${updated.name} — catalog sync started`);
                  } else {
                    toast.success('Setting saved');
                  }
                  void refetch();
                }}
              />

              <RemovePluginDialog
                open={removeOpen()}
                plugin={plugin()}
                dependents={removeDependents()}
                busy={busy()}
                error={removeError()}
                onConfirm={(force) => void remove(force)}
                onClose={() => {
                  setRemoveOpen(false);
                  setRemoveDependents([]);
                  setRemoveError(null);
                }}
              />
            </>
          );
        }}
      </Show>
    </div>
  );
}
