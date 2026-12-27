import { A, useNavigate } from '@solidjs/router';
import { For, Show, createEffect, createResource, createSignal, onCleanup } from 'solid-js';
import { DependencyBadges } from '../components/DependencyBadges';
import { DiscoverPlugins } from '../components/DiscoverPlugins';
import { DocsLink } from '../components/DocsLink';
import { HelpHint } from '../components/HelpHint';
import { PageHeader } from '../components/PageHeader';
import { RemovePluginDialog } from '../components/RemovePluginDialog';
import { Badge, Button, DataTable, Dialog, DropdownMenu, DropdownMenuItem, EmptyState, ErrorState, Icon, Input, Label, Spinner, Tabs, type Column } from '../uikit';
import { adminApi, errorDependents, errorText } from '../lib/api';
import { formatRelative, formatTimestamp, formatTtl, shortHash } from '../lib/format';
import { pluginLabel, pluginPurpose } from '../lib/pluginHelp';
import { toast } from '../lib/toast';
import { pluginUpdateBadge, pluginUpdateReason, pluginUpdateSupported, updateAllLabel } from '../lib/update';
import type { Plugin, Setting } from '../lib/types';
import {
  SYNC_POLL_MS,
  type CatalogOauth,
  catalogCountsLabel,
  catalogState,
  needsSettingsMessage,
  oauthCatalog,
  pluginDependents,
  pluginStatusColor,
  refreshTooltip,
  splitMissingSettings,
} from '../lib/status';

interface SettingPair {
  key: string;
  value: string;
}

export function Plugins() {
  const navigate = useNavigate();
  // D336: OAuth settings are connection state (the backend keeps them in `missing_settings`
  // for onboarding, D300); load their live status next to the plugin list so connected
  // OAuth plugins show their catalog counts and connection wording.
  const [oauthStates, setOauthStates] = createSignal<Record<string, CatalogOauth>>({});
  const [plugins, { refetch }] = createResource(async () => {
    const items = (await adminApi.plugins.list()).items;
    const settings = await adminApi.settings
      .list()
      .then((response) => response.items)
      .catch(() => [] as Setting[]);
    const namesByPlugin = new Map<string, string[]>();
    for (const setting of settings) {
      if (setting.kind !== 'oauth') continue;
      for (const key of [setting.plugin_id, setting.plugin_key]) {
        const names = namesByPlugin.get(key) ?? [];
        if (!names.includes(setting.name)) names.push(setting.name);
        namesByPlugin.set(key, names);
      }
    }
    const states: Record<string, CatalogOauth> = {};
    await Promise.all(
      items.map(async (plugin) => {
        const names = namesByPlugin.get(plugin.id) ?? namesByPlugin.get(plugin.plugin_key) ?? [];
        if (names.length === 0) return;
        const status = await adminApi.oauth.status(plugin.id).catch(() => null);
        states[plugin.id] = oauthCatalog(names, status);
      }),
    );
    setOauthStates(states);
    return items;
  });
  const oauthFor = (plugin: Plugin): CatalogOauth | undefined => oauthStates()[plugin.id];
  const [updates, { mutate: mutateUpdates, refetch: refetchUpdates }] = createResource(async () => {
    try {
      return await adminApi.plugins.updates();
    } catch {
      return null;
    }
  });
  const [refreshing, setRefreshing] = createSignal(false);
  const [updatesChecking, setUpdatesChecking] = createSignal(false);
  const [updatingAll, setUpdatingAll] = createSignal(false);
  const [updatingId, setUpdatingId] = createSignal<string | null>(null);

  // While a dynamic catalog sync is running (for example right after a key was set), poll so
  // "Syncing…" turns into counts without a manual refresh (D186).
  const anySyncing = () => (plugins() ?? []).some((plugin) => catalogState(plugin, oauthFor(plugin)) === 'syncing');
  createEffect(() => {
    if (!anySyncing()) return;
    const timer = window.setInterval(() => void refetch(), SYNC_POLL_MS);
    onCleanup(() => window.clearInterval(timer));
  });

  const [installOpen, setInstallOpen] = createSignal(false);
  const [installTab, setInstallTab] = createSignal<'discover' | 'source'>('discover');
  const [source, setSource] = createSignal('');
  const [pairs, setPairs] = createSignal<SettingPair[]>([]);
  const [installing, setInstalling] = createSignal(false);
  const [installingId, setInstallingId] = createSignal<string | null>(null);
  const [installError, setInstallError] = createSignal<unknown>(null);

  const [removeTarget, setRemoveTarget] = createSignal<Plugin | null>(null);
  const [removeDependents, setRemoveDependents] = createSignal<string[]>([]);
  const [removeError, setRemoveError] = createSignal<Error | null>(null);
  const [removing, setRemoving] = createSignal(false);
  const [busyId, setBusyId] = createSignal<string | null>(null);

  const refresh = async () => {
    setRefreshing(true);
    try {
      await Promise.all([refetch(), refetchUpdates()]);
    } finally {
      setRefreshing(false);
    }
  };

  const checkUpdates = async () => {
    setUpdatesChecking(true);
    try {
      const next = await adminApi.plugins.updatesCheck();
      mutateUpdates(next);
      if (!next.enabled) toast.info('Automatic plugin update checks are disabled in config');
      else if (next.available_count > 0) toast.info(`${next.available_count} plugin update(s) available`);
      else toast.success('All plugins are up to date');
      await refetch();
    } catch (err) {
      toast.error(errorText(err));
    } finally {
      setUpdatesChecking(false);
    }
  };

  const updatePlugin = async (plugin: Plugin) => {
    setUpdatingId(plugin.id);
    try {
      const updated = await adminApi.plugins.update(plugin.id);
      toast.success(`Updated ${updated.slug} to ${updated.version ?? 'the new version'}`);
      await Promise.all([refetch(), refetchUpdates()]);
    } catch (err) {
      toast.error(errorText(err));
    } finally {
      setUpdatingId(null);
    }
  };

  const updateAll = async () => {
    setUpdatingAll(true);
    try {
      const result = await adminApi.plugins.updateAll();
      if (result.failed_count > 0) {
        const failed = result.results.filter((item) => item.status === 'failed');
        toast.error(
          `Updated ${result.updated_count} plugin(s), ${result.failed_count} failed` +
            (failed[0]?.error ? ` — ${failed[0].error.message}` : ''),
        );
      } else {
        toast.success(`Updated ${result.updated_count} plugin(s)`);
      }
      await Promise.all([refetch(), refetchUpdates()]);
    } catch (err) {
      toast.error(errorText(err));
    } finally {
      setUpdatingAll(false);
    }
  };

  const copyPluginId = async (plugin: Plugin) => {
    try {
      await navigator.clipboard.writeText(plugin.id);
      toast.success('Copied plugin id');
    } catch {
      toast.error('Could not copy to the clipboard');
    }
  };

  const openInstall = () => {
    setSource('');
    setPairs([]);
    setInstallError(null);
    setInstallTab('discover');
    setInstallOpen(true);
  };

  const finishInstall = async (plugin: Plugin) => {
    toast.success(`Installed ${plugin.slug} (${plugin.status})`);
    setInstallOpen(false);
    await Promise.all([refetch(), refetchUpdates()]);
    navigate(`/plugins/${encodeURIComponent(plugin.id)}?tab=settings`);
  };

  const submitInstall = async () => {
    const value = source().trim();
    if (!value) {
      setInstallError(
        new Error(
          'Enter a source: a GitHub release URL, github:org/repo:tag:asset, registry:<plugin-id>, file:/abs/path.wasm or /abs/path.wasm',
        ),
      );
      return;
    }
    const map: Record<string, string> = {};
    for (const pair of pairs()) {
      const key = pair.key.trim();
      if (key) map[key] = pair.value;
    }
    setInstalling(true);
    setInstallError(null);
    try {
      const plugin = await adminApi.plugins.install(value, Object.keys(map).length ? map : undefined);
      await finishInstall(plugin);
    } catch (err) {
      setInstallError(err);
      toast.error(errorText(err));
    } finally {
      setInstalling(false);
    }
  };

  const installFromRegistry = async (installSource: string, replace?: string) => {
    const id = installSource.split(':').pop() ?? installSource;
    setInstallingId(id);
    setInstallError(null);
    try {
      const plugin = await adminApi.plugins.install(installSource, undefined, replace);
      await finishInstall(plugin);
    } catch (err) {
      setInstallError(err);
      toast.error(errorText(err));
    } finally {
      setInstallingId(null);
    }
  };

  const refreshPlugin = async (plugin: Plugin) => {
    setBusyId(plugin.id);
    try {
      const updated = await adminApi.plugins.refresh(plugin.id);
      if (updated.status === 'error') toast.info(`Refreshed ${plugin.slug}: status is error`);
      else if (updated.sync_error) toast.error(`Refreshed ${plugin.slug}: sync failed — ${updated.sync_error}`);
      else toast.success(`Refreshed ${plugin.slug}`);
      await Promise.all([refetch(), refetchUpdates()]);
    } catch (err) {
      toast.error(errorText(err));
    } finally {
      setBusyId(null);
    }
  };

  const openRemove = (plugin: Plugin) => {
    setRemoveDependents(pluginDependents(plugin, plugins() ?? []));
    setRemoveError(null);
    setRemoveTarget(plugin);
  };

  const confirmRemove = async (force: boolean) => {
    const plugin = removeTarget();
    if (!plugin) return;
    setRemoving(true);
    setRemoveError(null);
    try {
      await adminApi.plugins.remove(plugin.id, force);
      toast.success(`Removed ${plugin.slug}`);
      setRemoveTarget(null);
      setRemoveDependents([]);
      await Promise.all([refetch(), refetchUpdates()]);
    } catch (err) {
      const dependents = errorDependents(err);
      if (dependents.length > 0) setRemoveDependents(dependents);
      else toast.error(errorText(err));
      setRemoveError(err instanceof Error ? err : new Error(errorText(err)));
    } finally {
      setRemoving(false);
    }
  };

  const columns: Column<Plugin>[] = [
    {
      name: 'plugin',
      label: 'Plugin',
      render: (plugin) => (
        <div class="max-w-[360px]">
          <A
            href={`/plugins/${encodeURIComponent(plugin.id)}`}
            class="font-medium text-foreground hover:text-brand hover:underline"
          >
            {pluginLabel(plugin)}
          </A>
          <Show when={pluginPurpose(plugin)}>
            <div class="mt-0.5 max-w-[360px] text-xs whitespace-normal text-muted-foreground">
              {pluginPurpose(plugin)}
            </div>
          </Show>
          <div class="mt-0.5 max-w-[320px] truncate font-mono text-xs text-muted-foreground" title={plugin.slug}>
            {plugin.slug}
          </div>
          <Show when={plugin.sha256}>
            <div class="max-w-[280px] truncate font-mono text-[11px] text-muted-foreground">
              sha256 {shortHash(plugin.sha256, 16)}
            </div>
          </Show>
          <Show when={plugin.dependencies.length > 0}>
            <DependencyBadges
              dependencies={plugin.dependencies}
              missing={plugin.missing_dependencies}
              class="mt-1.5 max-w-[300px]"
            />
          </Show>
        </div>
      ),
    },
    {
      name: 'status',
      label: 'Status',
      render: (plugin) => (
        <>
          <Badge color={pluginStatusColor(plugin.status)}>{plugin.status}</Badge>
          <Show when={plugin.status_error}>
            <div
              class="mt-1 max-w-[240px] truncate text-xs text-muted-foreground"
              title={plugin.status_error ?? ''}
            >
              {plugin.status_error}
            </div>
          </Show>
        </>
      ),
    },
    {
      name: 'version',
      label: 'Version',
      render: (plugin) => (
        <div class="whitespace-nowrap">
          <span>{plugin.version ?? '—'}</span>
          <Show when={plugin.update}>
            {(update) => (
              <div class="mt-1 flex items-center gap-1.5">
                <Show
                  when={pluginUpdateSupported(update())}
                  fallback={
                    <>
                      <Badge color="amber">incompatible</Badge>
                      <HelpHint label="Why this update is not compatible">{pluginUpdateReason(update())}</HelpHint>
                    </>
                  }
                >
                  <Badge color="blue">{pluginUpdateBadge(update())}</Badge>
                  <Button
                    size="xs"
                    loading={updatingId() === plugin.id}
                    disabled={updatingAll()}
                    onClick={() => void updatePlugin(plugin)}
                  >
                    Update
                  </Button>
                  <HelpHint label="Update leaves settings, prices and data intact">
                    Installs {update().version} from {update().origin === 'registry' ? update().registry : 'GitHub'};
                    settings, operator prices and data are preserved.
                  </HelpHint>
                </Show>
              </div>
            )}
          </Show>
        </div>
      ),
    },
    {
      name: 'source',
      label: 'Source',
      render: (plugin) => <Badge color={plugin.source === 'github' ? 'blue' : 'gray'}>{plugin.source}</Badge>,
    },
    {
      name: 'hosts',
      label: 'Hosts',
      render: (plugin) => (
        <div class="max-w-[180px] truncate text-xs text-muted-foreground">
          {plugin.hosts.length > 0 ? plugin.hosts.join(', ') : '—'}
        </div>
      ),
    },
    {
      name: 'catalog',
      label: 'Catalog',
      render: (plugin) => {
        const oauth = () => oauthFor(plugin);
        const state = () => catalogState(plugin, oauth());
        const oauthOnly = () => {
          const split = splitMissingSettings(plugin, oauth()?.oauthSettings);
          return split.oauth.length > 0 && split.keys.length === 0;
        };
        return (
        <div class="max-w-[260px] whitespace-normal">
          <Show when={plugin.catalog_ttl_s > 0} fallback={<Badge color="gray">static</Badge>}>
            <Badge color="blue">dynamic</Badge>
            <div class="mt-1 text-xs text-muted-foreground">TTL {formatTtl(plugin.catalog_ttl_s)}</div>
          </Show>
          <Show when={state() === 'needs-settings'}>
            <div class="mt-1.5 max-w-[260px] rounded-lg border border-warning/40 bg-warning/10 px-2 py-1 text-xs">
              <div class="flex items-start gap-1">
                <Icon name="ph:warning" class="mt-0.5 size-3.5 shrink-0 text-warning" />
                <span class="whitespace-normal">{needsSettingsMessage(plugin, oauth())}</span>
              </div>
              <A
                href={`/plugins/${encodeURIComponent(plugin.id)}?tab=settings`}
                class="mt-0.5 inline-flex font-medium text-brand hover:underline"
              >
                {oauthOnly() ? 'Connect account →' : `Set ${plugin.missing_settings.join(', ')} →`}
              </A>
            </div>
          </Show>
          <Show when={state() === 'syncing'}>
            <div class="mt-1 flex items-center gap-1.5 text-xs text-brand">
              <Spinner class="size-3.5" />
              Syncing…
            </div>
          </Show>
          <Show
            when={
              state() !== 'needs-settings' &&
              state() !== 'syncing' &&
              (plugin.catalog_ttl_s === 0 || plugin.synced_at > 0)
            }
          >
            <div class="mt-1 text-xs text-muted-foreground">{catalogCountsLabel(plugin)}</div>
          </Show>
          <Show when={plugin.catalog_ttl_s > 0 && plugin.synced_at > 0}>
            <div class="mt-0.5 text-xs text-muted-foreground" title={formatTimestamp(plugin.synced_at)}>
              synced {formatRelative(plugin.synced_at)}
            </div>
          </Show>
          <Show when={plugin.sync_error}>
            <div class="mt-1 flex items-center gap-1 text-xs text-destructive" title={plugin.sync_error ?? ''}>
              <Icon name="ph:warning" class="size-3.5" />
              <span class="max-w-[180px] truncate">{plugin.sync_error}</span>
            </div>
          </Show>
        </div>
        );
      },
    },
    {
      name: 'installed_at',
      label: 'Installed',
      render: (plugin) => (
        <span class="text-xs text-muted-foreground" title={formatTimestamp(plugin.installed_at)}>
          {formatRelative(plugin.installed_at)}
        </span>
      ),
    },
  ];

  const availableCount = () => updates()?.available_count ?? 0;

  return (
    <div>
      <PageHeader
        title="Plugins"
        description={
          <>
            Provider modules installed into the router. Each plugin is a wasm component that declares models,
            tools, skills and settings.{' '}
            <DocsLink to="plugins">What is a plugin? →</DocsLink>{' '}
            <DocsLink to="catalogs">Dynamic catalogs &amp; sync →</DocsLink>{' '}
            <DocsLink to="dependencies">Dependencies →</DocsLink>
          </>
        }
        actions={
          <>
            <Button variant="outline" size="sm" loading={updatesChecking()} onClick={() => void checkUpdates()}>
              <Icon name="ph:arrow-clockwise" />
              Check for updates
            </Button>
            <Show when={availableCount() > 0}>
              <Button size="sm" loading={updatingAll()} onClick={() => void updateAll()}>
                <Icon name="ph:arrow-fat-up" />
                {updateAllLabel(availableCount())}
              </Button>
            </Show>
            <Button variant="outline" size="sm" loading={refreshing()} onClick={refresh}>
              <Icon name="ph:arrow-clockwise" />
              Refresh
            </Button>
            <Button size="sm" onClick={openInstall}>
              <Icon name="ph:plus" />
              Add plugin
            </Button>
          </>
        }
      />

      <Show when={updates()}>
        {(value) => (
          <p class="-mt-3 mb-4 text-xs text-muted-foreground">
            Plugin updates:{' '}
            <span class="font-medium text-foreground">{value().available_count} available</span>
            <Show when={value().incompatible_count > 0}> · {value().incompatible_count} incompatible</Show>
            {' · '}
            {value().checked_at ? `last checked ${formatRelative(Date.parse(value().checked_at!))}` : 'never checked'}
            <Show when={!value().enabled}> · automatic checks off</Show>
            <Show when={value().last_error}>
              {' '}
              · <span class="text-destructive">{value().last_error!.message}</span>
            </Show>{' '}
            <DocsLink to="pluginUpdates">Plugin updates →</DocsLink>
          </p>
        )}
      </Show>

      <Show when={plugins.error}>
        <ErrorState error={plugins.error} onRetry={() => void refetch()} class="mb-4" />
      </Show>

      <Show when={plugins.loading && !plugins()}>
        <Spinner class="size-6 text-muted-foreground" text="Loading plugins…" />
      </Show>

      <Show when={plugins()}>
        {(list) => (
          <Show
            when={list().length > 0}
            fallback={
              <EmptyState
                icon="ph:plug"
                title="No plugins installed"
                description="Install a provider module from the plugin registry (Discover), a GitHub release URL, or the absolute path of a .wasm file on this machine."
                action={
                  <Button onClick={openInstall}>
                    <Icon name="ph:plus" />
                    Add plugin
                  </Button>
                }
              />
            }
          >
            <DataTable
              columns={columns}
              data={list()}
              rowKey={(plugin) => plugin.id}
              actions={(plugin) => (
                <>
                  <Button
                    variant="outline"
                    size="xs"
                    loading={busyId() === plugin.id}
                    onClick={() => void refreshPlugin(plugin)}
                    title={refreshTooltip(plugin)}
                  >
                    <Icon name="ph:arrow-clockwise" />
                    Refresh
                  </Button>
                  <DropdownMenu triggerLabel="Plugin actions">
                    <Show when={pluginUpdateSupported(plugin.update)}>
                      <DropdownMenuItem icon="ph:arrow-fat-up" onSelect={() => void updatePlugin(plugin)}>
                        Update to {plugin.update?.version}
                      </DropdownMenuItem>
                    </Show>
                    <DropdownMenuItem
                      icon="ph:arrow-square-out"
                      onSelect={() => navigate(`/plugins/${encodeURIComponent(plugin.id)}`)}
                    >
                      View details
                    </DropdownMenuItem>
                    <DropdownMenuItem icon="ph:copy" onSelect={() => void copyPluginId(plugin)}>
                      Copy plugin id
                    </DropdownMenuItem>
                    <DropdownMenuItem variant="destructive" onSelect={() => openRemove(plugin)}>
                      Remove plugin
                    </DropdownMenuItem>
                  </DropdownMenu>
                </>
              )}
            />
          </Show>
        )}
      </Show>

      <Dialog
        open={installOpen()}
        onClose={() => setInstallOpen(false)}
        title="Add plugin"
        description="Pick a plugin from a registry, or install from a source. The router fetches or reads the wasm itself, describes it, runs the install hook and registers its models and tools."
        class={installTab() === 'discover' ? 'max-w-3xl' : 'max-w-xl'}
        footer={
          <Show
            when={installTab() === 'source'}
            fallback={
              <Button variant="outline" size="md" onClick={() => setInstallOpen(false)} disabled={installingId() !== null}>
                Close
              </Button>
            }
          >
            <Button variant="outline" size="md" onClick={() => setInstallOpen(false)} disabled={installing()}>
              Cancel
            </Button>
            <Button size="md" loading={installing()} onClick={() => void submitInstall()}>
              Install
            </Button>
          </Show>
        }
      >
        <Tabs
          idPrefix="install-tabs"
          ariaLabel="Add plugin methods"
          class="mb-4"
          value={installTab()}
          onChange={(value) => setInstallTab(value === 'source' ? 'source' : 'discover')}
          tabs={[
            { label: 'Discover', value: 'discover' },
            { label: 'From source', value: 'source' },
          ]}
        />
        <Show when={installTab() === 'discover'}>
          <div id="install-tabs-panel-discover" role="tabpanel" aria-labelledby="install-tabs-tab-discover">
            <DiscoverPlugins
              installingId={installingId()}
              installError={installError()}
              onInstall={(value, replace) => void installFromRegistry(value, replace)}
            />
          </div>
        </Show>
        <Show when={installTab() === 'source'}>
          <div
            id="install-tabs-panel-source"
            role="tabpanel"
            aria-labelledby="install-tabs-tab-source"
            class="flex flex-col gap-4"
          >
            <div class="flex flex-col gap-1.5">
              <div class="flex items-center justify-between gap-2">
                <Label for="install-source">Source</Label>
                <DocsLink to="installUpdateRemove">Install sources →</DocsLink>
              </div>
              <Input
                id="install-source"
                class="font-mono"
                placeholder="https://github.com/<org>/<repo>/releases/download/v0.5.0/<asset>.wasm"
                value={source()}
                onInput={(event) => setSource(event.currentTarget.value)}
              />
              <p class="text-xs text-muted-foreground">
                or <code>file:/abs/path.wasm</code> · aliases <code>github:org/repo:tag:asset</code> and{' '}
                <code>/abs/path.wasm</code>. Local modules are read from the router's machine (the browser cannot
                upload bytes). Tags are exact; <code>releases/latest</code> is resolved and pinned at install.
              </p>
            </div>

            <div class="flex flex-col gap-2">
              <div class="flex items-center justify-between gap-2">
                <div class="flex items-center gap-1.5">
                  <Label>Settings (optional)</Label>
                  <HelpHint label="What are install settings?">
                    Values for settings the plugin declares in its descriptor (for example <code>api_key</code>),
                    applied before the install hook runs. Secrets stay masked in the API.
                  </HelpHint>
                  <DocsLink to="settingsKeys">Settings &amp; keys →</DocsLink>
                </div>
                <Button variant="ghost" size="xs" onClick={() => setPairs((p) => [...p, { key: '', value: '' }])}>
                  <Icon name="ph:plus" />
                  Add setting
                </Button>
              </div>
              <Show
                when={pairs().length > 0}
                fallback={
                  <p class="text-xs text-muted-foreground">
                    Optional pre-set settings applied before the install hook (same fields as the plugin's
                    Settings tab). Unknown names are rejected.
                  </p>
                }
              >
                <div class="flex flex-col gap-2">
                  <For each={pairs()}>
                    {(pair, index) => (
                      <div class="flex items-center gap-2">
                        <Input
                          size="sm"
                          class="font-mono"
                          placeholder="setting name"
                          value={pair.key}
                          onInput={(event) =>
                            setPairs((list) =>
                              list.map((item, i) =>
                                i === index() ? { ...item, key: event.currentTarget.value } : item,
                              ),
                            )
                          }
                        />
                        <Input
                          size="sm"
                          class="font-mono"
                          placeholder="value"
                          value={pair.value}
                          onInput={(event) =>
                            setPairs((list) =>
                              list.map((item, i) =>
                                i === index() ? { ...item, value: event.currentTarget.value } : item,
                              ),
                            )
                          }
                        />
                        <Button
                          variant="ghost"
                          size="icon"
                          class="size-9 shrink-0 text-muted-foreground hover:text-destructive"
                          aria-label="Remove setting"
                          onClick={() => setPairs((list) => list.filter((_, i) => i !== index()))}
                        >
                          <Icon name="ph:trash" class="size-4" />
                        </Button>
                      </div>
                    )}
                  </For>
                </div>
              </Show>
            </div>

            <Show when={installError()}>
              <ErrorState error={installError()} />
            </Show>
          </div>
        </Show>
      </Dialog>

      <RemovePluginDialog
        open={removeTarget() !== null}
        plugin={removeTarget()}
        dependents={removeDependents()}
        busy={removing()}
        error={removeError()}
        onConfirm={(force) => void confirmRemove(force)}
        onClose={() => {
          setRemoveTarget(null);
          setRemoveDependents([]);
          setRemoveError(null);
        }}
      />
    </div>
  );
}
