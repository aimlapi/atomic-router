import { For, Show, createEffect, createResource, createSignal } from 'solid-js';
import { Badge, Button, EmptyState, ErrorState, Icon, Input, Select, Spinner } from '../uikit';
import { adminApi, errorText } from '../lib/api';
import { DocsLink } from './DocsLink';
import { formatRelative, unixMs } from '../lib/format';
import { toast } from '../lib/toast';
import type { Registry, RegistryPlugin } from '../lib/types';

/** Short slug from a plugin id like `github:o/r:atomic_router_provider_openrouter.wasm`. */
function pluginSlug(id: string): string {
  const last = id.split(':').pop() ?? id;
  return last.replace(/\.wasm$/, '').replace(/^atomic_router_/, '');
}

function registryOrder(a: Registry, b: Registry): number {
  if (a.kind !== b.kind) return a.kind === 'default' ? -1 : 1;
  return a.id.localeCompare(b.id);
}

function PluginCard(props: {
  plugin: RegistryPlugin;
  registry: Registry;
  busy: boolean;
  disabled: boolean;
  onInstall: (source: string, replace?: string) => void;
}) {
  const p = () => props.plugin;
  const incompatibleLabel = () =>
    !p().router_version_ok && p().min_router_version
      ? `needs atomic-router ≥ ${p().min_router_version}`
      : `contract ${p().contract}`;
  const canInstall = () => p().compatible && p().router_version_ok && !props.busy && !props.disabled;
  const source = () => `registry:${props.registry.repo}:${p().id}`;
  const replaceTarget = () => p().installed_elsewhere_plugin_id ?? undefined;

  return (
    <div class="flex flex-col gap-2 rounded-xl border border-border bg-card p-3">
      <div class="flex items-start justify-between gap-2">
        <div class="min-w-0">
          <div class="truncate text-sm font-semibold text-foreground">{p().name}</div>
          <div class="truncate font-mono text-xs text-muted-foreground">{p().id}</div>
        </div>
        <Badge color={p().compatible && p().router_version_ok ? 'green' : 'amber'}>
          {p().version} · contract {p().contract}
        </Badge>
      </div>
      <p class="text-xs whitespace-normal text-muted-foreground">{p().description}</p>
      <div class="flex flex-wrap items-center gap-1">
        <Show when={p().category}>
          <Badge color="gray">{p().category}</Badge>
        </Show>
        <For each={p().tags ?? []}>{(tag) => <Badge color="gray">{tag}</Badge>}</For>
        <For each={p().dependencies ?? []}>{(dep) => <Badge color="blue">dep {dep}</Badge>}</For>
      </div>
      <Show when={!p().compatible || !p().router_version_ok}>
        <div class="text-xs text-warning">Incompatible — {incompatibleLabel()}</div>
      </Show>
      <Show when={p().installed_elsewhere && replaceTarget()}>
        <div class="text-xs text-muted-foreground">
          Installed under an older key (<span class="font-mono">{p().installed_elsewhere_plugin_id}</span>)
        </div>
      </Show>
      <div class="mt-auto flex flex-wrap items-center justify-end gap-2 pt-1">
        <Show when={p().installed && !p().update_available}>
          <span class="inline-flex items-center gap-1 text-xs font-medium text-success">
            <Icon name="ph:check" class="size-3.5" />
            Installed {p().installed_version ? `(${p().installed_version})` : ''}
          </span>
        </Show>
        <Show when={p().installed_elsewhere && replaceTarget()}>
          <Button
            size="xs"
            loading={props.busy}
            disabled={!canInstall()}
            onClick={() => props.onInstall(source(), replaceTarget())}
          >
            Replace {pluginSlug(p().installed_elsewhere_plugin_id ?? '')} (keeps settings)
          </Button>
          <Show when={!props.busy}>
            <Button variant="ghost" size="xs" disabled={!canInstall()} onClick={() => props.onInstall(source())}>
              Install alongside
            </Button>
          </Show>
        </Show>
        <Show when={!p().installed_elsewhere}>
          <Show when={p().installed && p().update_available}>
            <Button size="xs" loading={props.busy} disabled={!canInstall()} onClick={() => props.onInstall(source())}>
              {p().compatible && p().router_version_ok ? `Update to ${p().version}` : 'Reinstall'}
            </Button>
          </Show>
          <Show when={p().installed && !p().update_available}>
            <Button
              variant="ghost"
              size="xs"
              loading={props.busy}
              disabled={!canInstall()}
              onClick={() => props.onInstall(source())}
            >
              Reinstall
            </Button>
          </Show>
          <Show when={!p().installed}>
            <Button size="xs" loading={props.busy} disabled={!canInstall()} onClick={() => props.onInstall(source())}>
              Install
            </Button>
          </Show>
        </Show>
      </div>
    </div>
  );
}

/** Discover tab of the add-plugin dialog (D261): registry selector, Add repository,
 * search, registry plugin cards with Install / Update / Replace (D275 §2.10). */
export function DiscoverPlugins(props: {
  installingId: string | null;
  installError: unknown;
  onInstall: (source: string, replace?: string) => void;
}) {
  const [registries, { refetch: refetchRegistries }] = createResource(async () => {
    const items = (await adminApi.registries.list()).items;
    return items.filter((item) => item.state === 'active').sort(registryOrder);
  });
  const [selectedId, setSelectedId] = createSignal('');
  const active = () => registries() ?? [];

  createEffect(() => {
    const list = active();
    if (list.length === 0) {
      if (selectedId()) setSelectedId('');
      return;
    }
    if (!list.some((item) => item.id === selectedId())) setSelectedId(list[0]!.id);
  });

  const selected = () => active().find((item) => item.id === selectedId()) ?? null;
  const autoSynced = new Set<string>();

  const [registryPlugins, { refetch: refetchPlugins }] = createResource(
    () => selectedId() || undefined,
    async (id) => await adminApi.registries.plugins(id),
  );

  const syncRegistry = async (registry: Registry, quiet = false) => {
    try {
      const next = await adminApi.registries.sync(registry.id);
      if (next.sync_error) toast.error(`Sync failed: ${next.sync_error}`);
      else if (!quiet) toast.success(`Synced ${next.repo} (${next.plugin_count} plugins)`);
      await refetchRegistries();
      await refetchPlugins();
    } catch (err) {
      toast.error(errorText(err));
    }
  };

  // Auto-sync once when the selected registry was never synced (plan §2.10).
  createEffect(() => {
    const current = selected();
    if (!current || current.synced_at !== 0 || autoSynced.has(current.id)) return;
    autoSynced.add(current.id);
    void syncRegistry(current, true);
  });

  const [search, setSearch] = createSignal('');
  const filtered = () => {
    const query = search().trim().toLowerCase();
    const items = registryPlugins()?.items ?? [];
    if (!query) return items;
    return items.filter((item) =>
      [item.id, item.name, item.description, ...(item.tags ?? [])].some((field) =>
        field.toLowerCase().includes(query),
      ),
    );
  };

  const [repoInput, setRepoInput] = createSignal('');
  const [addingRepo, setAddingRepo] = createSignal(false);
  const [repoError, setRepoError] = createSignal<unknown>(null);
  const addRepository = async (event?: SubmitEvent) => {
    event?.preventDefault();
    const value = repoInput().trim();
    if (!value) return;
    setAddingRepo(true);
    setRepoError(null);
    try {
      const registry = await adminApi.registries.add(value);
      setRepoInput('');
      await refetchRegistries();
      setSelectedId(registry.id);
      toast.success(`Added registry ${registry.repo}`);
    } catch (err) {
      setRepoError(err);
      toast.error(errorText(err));
    } finally {
      setAddingRepo(false);
    }
  };

  const removeRegistry = async (registry: Registry) => {
    try {
      await adminApi.registries.remove(registry.id);
      toast.success(`Removed registry ${registry.repo}`);
      await refetchRegistries();
      await refetchPlugins();
    } catch (err) {
      toast.error(errorText(err));
    }
  };

  const syncedLabel = (registry: Registry) => {
    const ms = unixMs(registry.synced_at);
    if (!ms) return 'never synced — Sync now';
    return `${registry.repo} · synced ${formatRelative(ms)}`;
  };

  return (
    <div class="flex flex-col gap-4">
      <div class="flex flex-col gap-1.5">
        <div class="flex flex-wrap items-center justify-between gap-2">
          <div class="text-xs font-medium text-muted-foreground">Registry</div>
          <DocsLink to="registries">Registries →</DocsLink>
        </div>
        <Show
          when={active().length > 0}
          fallback={
            <div class="rounded-lg border border-dashed border-border px-3 py-2 text-xs text-muted-foreground">
              No active registry. Add a repository below (owner/repo or https://github.com/owner/repo).
            </div>
          }
        >
          <div class="flex flex-wrap items-center gap-2">
            <Select
              class="min-w-0 flex-1 sm:max-w-sm"
              ariaLabel="Registry"
              items={active().map((registry) => ({
                label: `${registry.repo}${registry.kind === 'default' ? ' (default)' : ''}`,
                value: registry.id,
              }))}
              value={selectedId()}
              onValueChange={setSelectedId}
            />
            <Show when={selected()}>
              {(registry) => (
                <>
                  <span class="text-xs text-muted-foreground">{syncedLabel(registry())}</span>
                  <Button
                    variant="outline"
                    size="xs"
                    loading={registryPlugins.loading}
                    onClick={() => void syncRegistry(registry())}
                  >
                    <Icon name="ph:arrow-clockwise" />
                    Sync now
                  </Button>
                  <Button
                    variant="ghost"
                    size="xs"
                    class="text-muted-foreground hover:text-destructive"
                    onClick={() => void removeRegistry(registry())}
                  >
                    <Icon name="ph:trash" class="size-3.5" />
                    Remove
                  </Button>
                </>
              )}
            </Show>
          </div>
        </Show>
        <Show when={selected()?.sync_error}>
          <div class="flex items-center gap-1 text-xs text-destructive">
            <Icon name="ph:warning" class="size-3.5 shrink-0" />
            <span class="break-words">{selected()!.sync_error}</span>
          </div>
        </Show>
      </div>

      <form class="flex flex-wrap items-center gap-2" onSubmit={(event) => void addRepository(event)}>
        <Input
          aria-label="Add repository"
          class="min-w-0 flex-1 font-mono"
          placeholder="owner/repo"
          value={repoInput()}
          onInput={(event) => setRepoInput(event.currentTarget.value)}
        />
        <Button type="submit" variant="outline" size="sm" loading={addingRepo()} disabled={!repoInput().trim()}>
          <Icon name="ph:plus" />
          Add repository
        </Button>
      </form>
      <Show when={repoError()}>
        <ErrorState error={repoError()} />
      </Show>

      <Input
        aria-label="Search plugins"
        placeholder="Search by name, id, description or tag…"
        value={search()}
        onInput={(event) => setSearch(event.currentTarget.value)}
      />

      <Show when={props.installError}>
        <ErrorState error={props.installError} />
      </Show>
      <Show when={props.installingId}>
        <div class="flex items-center gap-2 text-xs text-muted-foreground">
          <Spinner class="size-3.5" />
          Installing — fetching the wasm, verifying and describing it…
        </div>
      </Show>

      <Show when={registryPlugins.error}>
        <ErrorState error={registryPlugins.error} onRetry={() => void refetchPlugins()} />
      </Show>
      <Show when={!selected()}>
        <EmptyState
          icon="ph:plug"
          title="No registry selected"
          description="Add a repository above to browse its registry.json."
        />
      </Show>
      <Show when={selected() && registryPlugins.loading && !registryPlugins()}>
        <div class="flex items-center gap-2 text-sm text-muted-foreground">
          <Spinner class="size-4" />
          Loading registry plugins…
        </div>
      </Show>
      <Show when={selected() && registryPlugins()}>
        {(response) => (
          <Show
            when={filtered().length > 0}
            fallback={
              <EmptyState
                icon="ph:package"
                title={search().trim() ? 'No matching plugins' : 'No plugins in this registry'}
                description={
                  search().trim()
                    ? 'Clear the search to see every plugin in this registry.'
                    : 'Push a registry.json with a plugins array to this repository.'
                }
              />
            }
          >
            <div class="grid max-h-[420px] grid-cols-1 gap-3 overflow-y-auto pr-1 sm:grid-cols-2">
              <For each={filtered()}>
                {(plugin) => (
                  <PluginCard
                    plugin={plugin}
                    registry={response().registry}
                    busy={props.installingId === plugin.id}
                    disabled={props.installingId !== null}
                    onInstall={props.onInstall}
                  />
                )}
              </For>
            </div>
          </Show>
        )}
      </Show>

      <div class="flex flex-wrap items-center gap-3 border-t border-border pt-2 text-xs">
        <DocsLink to="installUpdateRemove">Install sources →</DocsLink>
        <DocsLink to="registryIndexSchema">Index schema →</DocsLink>
        <DocsLink to="registryTrust">Trust &amp; offline →</DocsLink>
      </div>
    </div>
  );
}
