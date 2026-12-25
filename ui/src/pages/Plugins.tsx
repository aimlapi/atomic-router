import { A, useNavigate } from '@solidjs/router';
import { For, Show, createEffect, createResource, createSignal, onCleanup } from 'solid-js';
import { DependencyBadges } from '../components/DependencyBadges';
import { PageHeader } from '../components/PageHeader';
import { RemovePluginDialog } from '../components/RemovePluginDialog';
import { Badge } from '../components/ui/Badge';
import { Button } from '../components/ui/Button';
import { Dialog } from '../components/ui/Dialog';
import { DropdownMenu, DropdownMenuItem } from '../components/ui/DropdownMenu';
import { Icon } from '../components/ui/Icon';
import { Input } from '../components/ui/Input';
import { Label } from '../components/ui/Label';
import { Spinner } from '../components/ui/Spinner';
import { EmptyState, ErrorState } from '../components/ui/States';
import { Table, TBody, TD, TH, THead, TR } from '../components/ui/Table';
import { adminApi, errorDependents, errorMessage } from '../lib/api';
import { formatRelative, formatTimestamp, formatTtl, shortHash } from '../lib/format';
import { pluginLabel, pluginPurpose } from '../lib/pluginHelp';
import { toast } from '../lib/toast';
import type { Plugin } from '../lib/types';
import {
  SYNC_POLL_MS,
  catalogCountsLabel,
  catalogState,
  needsSettingsMessage,
  pluginDependents,
  pluginStatusColor,
  refreshTooltip,
} from '../lib/status';

interface SettingPair {
  key: string;
  value: string;
}

export function Plugins() {
  const navigate = useNavigate();
  const [plugins, { refetch }] = createResource(async () => (await adminApi.plugins.list()).items);
  const [refreshing, setRefreshing] = createSignal(false);

  // While a dynamic catalog sync is running (for example right after a key was set), poll so
  // "Syncing…" turns into counts without a manual refresh (D186).
  const anySyncing = () => (plugins() ?? []).some((plugin) => catalogState(plugin) === 'syncing');
  createEffect(() => {
    if (!anySyncing()) return;
    const timer = window.setInterval(() => void refetch(), SYNC_POLL_MS);
    onCleanup(() => window.clearInterval(timer));
  });

  const [installOpen, setInstallOpen] = createSignal(false);
  const [source, setSource] = createSignal('');
  const [pairs, setPairs] = createSignal<SettingPair[]>([]);
  const [installing, setInstalling] = createSignal(false);
  const [installError, setInstallError] = createSignal<unknown>(null);

  const [removeTarget, setRemoveTarget] = createSignal<Plugin | null>(null);
  const [removeDependents, setRemoveDependents] = createSignal<string[]>([]);
  const [removeError, setRemoveError] = createSignal<Error | null>(null);
  const [removing, setRemoving] = createSignal(false);
  const [busyId, setBusyId] = createSignal<string | null>(null);

  const refresh = async () => {
    setRefreshing(true);
    try {
      await refetch();
    } finally {
      setRefreshing(false);
    }
  };

  const openInstall = () => {
    setSource('');
    setPairs([]);
    setInstallError(null);
    setInstallOpen(true);
  };

  const submitInstall = async () => {
    const value = source().trim();
    if (!value) {
      setInstallError(new Error('Enter a source: github:org/repo:tag:asset or /abs/path/file.wasm'));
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
      toast.success(`Installed ${plugin.slug} (${plugin.status})`);
      setInstallOpen(false);
      await refetch();
      navigate(`/plugins/${encodeURIComponent(plugin.id)}`);
    } catch (err) {
      setInstallError(err);
      toast.error(errorMessage(err));
    } finally {
      setInstalling(false);
    }
  };

  const refreshPlugin = async (plugin: Plugin) => {
    setBusyId(plugin.id);
    try {
      const updated = await adminApi.plugins.refresh(plugin.id);
      if (updated.status === 'error') toast.info(`Refreshed ${plugin.slug}: status is error`);
      else if (updated.sync_error) toast.error(`Refreshed ${plugin.slug}: sync failed — ${updated.sync_error}`);
      else toast.success(`Refreshed ${plugin.slug}`);
      await refetch();
    } catch (err) {
      toast.error(errorMessage(err));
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
      await refetch();
    } catch (err) {
      const dependents = errorDependents(err);
      if (dependents.length > 0) setRemoveDependents(dependents);
      else toast.error(errorMessage(err));
      setRemoveError(err instanceof Error ? err : new Error(errorMessage(err)));
    } finally {
      setRemoving(false);
    }
  };

  return (
    <div>
      <PageHeader
        title="Plugins"
        description="Provider modules installed into the router. Each plugin is a wasm component that declares models, tools, skills and settings."
        actions={
          <>
            <Button variant="outline" size="sm" loading={refreshing()} onClick={refresh}>
              <Icon name="refresh" />
              Refresh
            </Button>
            <Button size="sm" onClick={openInstall}>
              <Icon name="plus" />
              Install plugin
            </Button>
          </>
        }
      />

      <Show when={plugins.error}>
        <ErrorState error={plugins.error} onRetry={() => void refetch()} class="mb-4" />
      </Show>

      <Show when={plugins.loading && !plugins()}>
        <Spinner label="Loading plugins…" />
      </Show>

      <Show when={plugins()}>
        {(list) => (
          <Show
            when={list().length > 0}
            fallback={
              <EmptyState
                icon="plug"
                title="No plugins installed"
                description="Install a provider module by GitHub release id or by the absolute path of a .wasm file on this machine."
                action={
                  <Button onClick={openInstall}>
                    <Icon name="plus" />
                    Install plugin
                  </Button>
                }
              />
            }
          >
            <Table>
              <THead>
                <TR class="border-0">
                  <TH>Plugin</TH>
                  <TH>Status</TH>
                  <TH>Version</TH>
                  <TH>Source</TH>
                  <TH>Hosts</TH>
                  <TH>Catalog</TH>
                  <TH>Installed</TH>
                  <TH class="text-right">Actions</TH>
                </TR>
              </THead>
              <TBody>
                <For each={list()}>
                  {(plugin) => (
                    <TR>
                      <TD>
                        <A
                          href={`/plugins/${encodeURIComponent(plugin.id)}`}
                          class="font-medium text-foreground hover:text-brand hover:underline"
                        >
                          {pluginLabel(plugin)}
                        </A>
                        <Show when={pluginPurpose(plugin)}>
                          <div class="mt-0.5 max-w-[360px] text-xs text-muted-foreground">
                            {pluginPurpose(plugin)}
                          </div>
                        </Show>
                        <div
                          class="mt-0.5 max-w-[320px] truncate font-mono text-xs text-muted-foreground"
                          title={plugin.slug}
                        >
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
                      </TD>
                      <TD>
                        <Badge color={pluginStatusColor(plugin.status)}>{plugin.status}</Badge>
                        <Show when={plugin.status_error}>
                          <div class="mt-1 max-w-[240px] truncate text-xs text-muted-foreground" title={plugin.status_error ?? ''}>
                            {plugin.status_error}
                          </div>
                        </Show>
                      </TD>
                      <TD class="whitespace-nowrap">{plugin.version ?? '—'}</TD>
                      <TD>
                        <Badge color={plugin.source === 'github' ? 'blue' : 'gray'}>{plugin.source}</Badge>
                      </TD>
                      <TD class="max-w-[180px] truncate text-xs text-muted-foreground">
                        {plugin.hosts.length > 0 ? plugin.hosts.join(', ') : '—'}
                      </TD>
                      <TD class="whitespace-nowrap">
                        <Show when={plugin.catalog_ttl_s > 0} fallback={<Badge color="gray">static</Badge>}>
                          <Badge color="blue">dynamic</Badge>
                          <div class="mt-1 text-xs text-muted-foreground">TTL {formatTtl(plugin.catalog_ttl_s)}</div>
                        </Show>
                        <Show when={catalogState(plugin) === 'needs-settings'}>
                          <div class="mt-1.5 max-w-[260px] rounded-lg border border-warning/40 bg-warning/10 px-2 py-1 text-xs">
                            <div class="flex items-start gap-1">
                              <Icon name="alert" class="mt-0.5 size-3.5 shrink-0 text-warning" />
                              <span class="whitespace-normal">{needsSettingsMessage(plugin)}</span>
                            </div>
                            <A
                              href={`/plugins/${encodeURIComponent(plugin.id)}?tab=settings`}
                              class="mt-0.5 inline-flex font-medium text-brand hover:underline"
                            >
                              Set {plugin.missing_settings.join(', ')} →
                            </A>
                          </div>
                        </Show>
                        <Show when={catalogState(plugin) === 'syncing'}>
                          <div class="mt-1 flex items-center gap-1.5 text-xs text-brand">
                            <Spinner class="size-3.5 py-0" />
                            Syncing…
                          </div>
                        </Show>
                        <Show
                          when={
                            catalogState(plugin) !== 'needs-settings' &&
                            catalogState(plugin) !== 'syncing' &&
                            (plugin.catalog_ttl_s === 0 || plugin.synced_at > 0)
                          }
                        >
                          <div class="mt-1 text-xs text-muted-foreground">{catalogCountsLabel(plugin)}</div>
                        </Show>
                        <Show when={plugin.catalog_ttl_s > 0 && plugin.synced_at > 0}>
                          <div
                            class="mt-0.5 text-xs text-muted-foreground"
                            title={formatTimestamp(plugin.synced_at)}
                          >
                            synced {formatRelative(plugin.synced_at)}
                          </div>
                        </Show>
                        <Show when={plugin.sync_error}>
                          <div class="mt-1 flex items-center gap-1 text-xs text-destructive" title={plugin.sync_error ?? ''}>
                            <Icon name="alert" class="size-3.5" />
                            <span class="max-w-[180px] truncate">{plugin.sync_error}</span>
                          </div>
                        </Show>
                      </TD>
                      <TD class="whitespace-nowrap text-xs text-muted-foreground" title={formatTimestamp(plugin.installed_at)}>
                        {formatRelative(plugin.installed_at)}
                      </TD>
                      <TD class="text-right">
                        <div class="flex items-center justify-end gap-1">
                          <Button
                            variant="outline"
                            size="xs"
                            loading={busyId() === plugin.id}
                            onClick={() => void refreshPlugin(plugin)}
                            title={refreshTooltip(plugin)}
                          >
                            <Icon name="refresh" />
                            Refresh
                          </Button>
                          <DropdownMenu
                            trigger={
                              <Button variant="ghost" size="icon" aria-label="Plugin actions">
                                <Icon name="more" />
                              </Button>
                            }
                          >
                            <DropdownMenuItem
                              icon="external"
                              onSelect={() => navigate(`/plugins/${encodeURIComponent(plugin.id)}`)}
                            >
                              View details
                            </DropdownMenuItem>
                            <DropdownMenuItem
                              icon="refresh"
                              onSelect={() => void refreshPlugin(plugin)}
                            >
                              Refresh catalog
                            </DropdownMenuItem>
                            <DropdownMenuItem
                              variant="destructive"
                              onSelect={() => openRemove(plugin)}
                            >
                              Remove plugin
                            </DropdownMenuItem>
                          </DropdownMenu>
                        </div>
                      </TD>
                    </TR>
                  )}
                </For>
              </TBody>
            </Table>
          </Show>
        )}
      </Show>

      <Dialog
        open={installOpen()}
        onClose={() => setInstallOpen(false)}
        title="Install plugin"
        description="POST /api/v1/admin/plugins — the router fetches or reads the wasm itself, describes it, runs the install hook and registers its models and tools."
        class="max-w-xl"
        footer={
          <>
            <Button variant="outline" size="md" onClick={() => setInstallOpen(false)} disabled={installing()}>
              Cancel
            </Button>
            <Button size="md" loading={installing()} onClick={() => void submitInstall()}>
              Install
            </Button>
          </>
        }
      >
        <div class="flex flex-col gap-4">
          <div class="flex flex-col gap-1.5">
            <Label for="install-source">Source</Label>
            <Input
              id="install-source"
              class="font-mono"
              placeholder="github:org/repo:tag:asset  or  /abs/path/file.wasm"
              value={source()}
              onInput={(event) => setSource(event.currentTarget.value)}
            />
            <p class="text-xs text-muted-foreground">
              GitHub release asset: <code>github:org/repo:tag:asset.wasm</code>. Local module: the absolute path of a{' '}
              <code>.wasm</code> file on the router's machine (the browser cannot upload bytes — the op reads a
              server-side path), e.g.{' '}
              <code class="break-all">/Users/you/atomic-router/target/wasm32-wasip2/release/atomic_router_test_plugin.wasm</code>.
            </p>
          </div>

          <div class="flex flex-col gap-2">
            <div class="flex items-center justify-between">
              <Label>Settings (optional)</Label>
              <Button variant="ghost" size="xs" onClick={() => setPairs((p) => [...p, { key: '', value: '' }])}>
                <Icon name="plus" />
                Add setting
              </Button>
            </div>
            <Show
              when={pairs().length > 0}
              fallback={
                <p class="text-xs text-muted-foreground">
                  Applied before the install hook, as if set by <code>PUT /settings</code>. Unknown names are rejected.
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
                            list.map((item, i) => (i === index() ? { ...item, key: event.currentTarget.value } : item)),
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
                            list.map((item, i) => (i === index() ? { ...item, value: event.currentTarget.value } : item)),
                          )
                        }
                      />
                      <button
                        type="button"
                        class="flex size-9 shrink-0 items-center justify-center rounded-md text-muted-foreground hover:bg-accent hover:text-destructive"
                        aria-label="Remove setting"
                        onClick={() => setPairs((list) => list.filter((_, i) => i !== index()))}
                      >
                        <Icon name="trash" class="size-4" />
                      </button>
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
