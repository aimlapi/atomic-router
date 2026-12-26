import { A } from '@solidjs/router';
import { Show, createResource, createSignal } from 'solid-js';
import { PageHeader } from '../components/PageHeader';
import { SettingEditorDialog } from '../components/SettingEditor';
import { UpdateAboutCard } from '../components/UpdateAbout';
import { Badge, Button, DataTable, EmptyState, ErrorState, Icon, Select, Spinner, Toggle, type Column } from '../uikit';
import { adminApi } from '../lib/api';
import { formatLocalTimestamp, formatUtcTimestamp } from '../lib/time';
import { isKeySetting } from '../lib/settings';
import { pluginHelp, pluginLabel } from '../lib/pluginHelp';
import { toast } from '../lib/toast';
import type { Plugin, Setting } from '../lib/types';

export function Settings() {
  const [pluginFilter, setPluginFilter] = createSignal('');
  const [reveal, setReveal] = createSignal(false);
  const [editing, setEditing] = createSignal<Setting | null>(null);
  const [editorOpen, setEditorOpen] = createSignal(false);
  const [refreshing, setRefreshing] = createSignal(false);
  const [fetchedAt, setFetchedAt] = createSignal<number | null>(null);

  const [plugins, { refetch: refetchPlugins }] = createResource(
    async () => (await adminApi.plugins.list()).items as Plugin[],
  );

  const [settings, { refetch, mutate }] = createResource(
    () => ({ plugin: pluginFilter(), reveal: reveal() }),
    async (key) => {
      const items = (await adminApi.settings.list(key.plugin || undefined, key.reveal)).items;
      setFetchedAt(Date.now());
      return items;
    },
  );

  const refresh = async () => {
    setRefreshing(true);
    try {
      await refetch();
    } finally {
      setRefreshing(false);
    }
  };

  const openEditor = (setting: Setting) => {
    setEditing(setting);
    setEditorOpen(true);
  };

  const rows = () => settings() ?? [];
  const pluginFor = (setting: Setting) =>
    (plugins() ?? []).find((item) => item.id === setting.plugin_id || item.plugin_key === setting.plugin_key);
  const unsetRequired = () => rows().filter((s) => s.required && s.value === null).length;

  const pluginItems = () => [
    { label: 'All plugins', value: '' },
    ...(plugins() ?? []).map((plugin) => ({ label: pluginLabel(plugin), value: plugin.id })),
  ];

  const columns: Column<Setting>[] = [
    {
      name: 'plugin',
      label: 'Plugin',
      render: (setting) => (
        <div class="max-w-[240px]">
          <Show
            when={pluginFor(setting)}
            fallback={
              <span class="text-xs text-muted-foreground" title={setting.plugin_id}>
                {setting.plugin_key}
              </span>
            }
          >
            {(plugin) => (
              <>
                <div class="truncate text-sm font-medium">{pluginLabel(plugin())}</div>
                <Show when={pluginHelp(plugin())}>
                  {(help) => <div class="truncate text-xs text-muted-foreground">{help().purpose}</div>}
                </Show>
                <div class="truncate font-mono text-[11px] text-muted-foreground" title={setting.plugin_id}>
                  {setting.plugin_key}
                </div>
              </>
            )}
          </Show>
        </div>
      ),
    },
    {
      name: 'name',
      label: 'Name',
      render: (setting) => <span class="font-mono text-xs">{setting.name}</span>,
    },
    {
      name: 'kind',
      label: 'Kind',
      render: (setting) => <Badge color={setting.kind === 'secret' ? 'amber' : 'gray'}>{setting.kind}</Badge>,
    },
    {
      name: 'required',
      label: 'Required',
      render: (setting) =>
        setting.required ? <Badge color="blue">required</Badge> : <span class="text-muted-foreground">no</span>,
    },
    {
      name: 'value',
      label: 'Value',
      render: (setting) => (
        <div class="max-w-[220px] truncate font-mono text-xs">
          <Show when={setting.value !== null} fallback={<span class="text-muted-foreground">unset</span>}>
            {setting.value}
          </Show>
        </div>
      ),
    },
    {
      name: 'default',
      label: 'Default',
      render: (setting) => (
        <div class="max-w-[180px] truncate font-mono text-xs text-muted-foreground">
          {setting.default ?? '—'}
        </div>
      ),
    },
    {
      name: 'description',
      label: 'Description',
      render: (setting) => (
        <div class="max-w-[280px] text-xs whitespace-normal text-muted-foreground">
          {setting.description ?? '—'}
          <Show when={isKeySetting(setting) && pluginFor(setting) && pluginHelp(pluginFor(setting)!)}>
            {(help) => (
              <div class="mt-1">
                <Show when={help().keyUrl} fallback={<span>Get the key: {help().keyHelp}</span>}>
                  <a
                    href={help().keyUrl}
                    target="_blank"
                    rel="noreferrer noopener"
                    class="inline-flex items-center gap-1 font-medium text-brand hover:underline"
                  >
                    Get the key: {help().keyHelp}
                    <Icon name="ph:arrow-square-out" class="size-3" />
                  </a>
                </Show>
                <div class="mt-0.5">{help().data}</div>
              </div>
            )}
          </Show>
        </div>
      ),
    },
  ];

  return (
    <div>
      <PageHeader
        title="Settings"
        description={
          <>
            Operator values for plugin-declared settings. Secret values are masked unless reveal is on; clearing a
            value falls back to the plugin default.
            <Show when={rows().length > 0}>
              <span class="ml-2 inline-flex items-center gap-1">
                <Badge color={unsetRequired() > 0 ? 'amber' : 'green'}>{unsetRequired()} required unset</Badge>
              </span>
            </Show>
          </>
        }
        actions={
          <Button variant="outline" size="sm" loading={refreshing()} onClick={refresh}>
            <Icon name="ph:arrow-clockwise" />
            Refresh
          </Button>
        }
      />

      <div class="mb-4 flex flex-col gap-3 rounded-xl border border-border bg-card p-3 sm:flex-row sm:items-center">
        <div class="flex flex-1 flex-col gap-1">
          <span class="text-xs font-medium text-muted-foreground">Plugin</span>
          <Select
            items={pluginItems()}
            value={pluginFilter()}
            onValueChange={setPluginFilter}
            class="sm:w-72"
            ariaLabel="Plugin filter"
          />
        </div>
        <div class="flex items-center gap-2 sm:pt-5">
          <Toggle checked={reveal()} onCheckedChange={setReveal} alt="Reveal secrets" />
          <span class="text-sm">
            Reveal secrets <span class="text-xs text-muted-foreground">(?reveal=true)</span>
          </span>
        </div>
      </div>

      <div class="mb-4 rounded-xl border border-border bg-card p-3 text-sm">
        <div class="flex items-center gap-2 font-medium">
          <Icon name="ph:key" class="size-4 text-brand" />
          How to set a key
        </div>
        <ol class="mt-1.5 list-decimal space-y-1 pl-5 text-xs text-muted-foreground">
          <li>
            Open the plugin's page under <A href="/plugins" class="font-medium text-brand hover:underline">Plugins</A>{' '}
            for its purpose, price/free limits and a link to where to get the key (the eight shipped plugins have
            one).
          </li>
          <li>
            Click <span class="font-medium text-foreground">Edit</span> on the plugin's{' '}
            <code class="text-foreground">api_key</code> row, paste the key and save. Secrets stay masked as{' '}
            <code class="text-foreground">••••</code> in the API.
          </li>
          <li>
            Saving a required key on a dynamic plugin starts its catalog sync automatically — Plugins shows
            “Syncing…” until the models and tools appear.
          </li>
        </ol>
      </div>

      <Show when={settings.error}>
        <ErrorState error={settings.error} onRetry={() => void refetch()} class="mb-4" />
      </Show>

      <Show when={settings.loading && !settings()}>
        <Spinner class="size-6 text-muted-foreground" text="Loading settings…" />
      </Show>

      <Show when={settings()}>
        {(list) => (
          <Show
            when={list().length > 0}
            fallback={
              <EmptyState
                icon="ph:sliders-horizontal"
                title={
                  pluginFilter()
                    ? 'No settings for this plugin'
                    : (plugins() ?? []).length === 0
                      ? 'No plugins installed yet'
                      : 'No settings yet'
                }
                description={
                  pluginFilter()
                    ? 'This plugin declares no settings. Clear the filter to see all plugins.'
                    : (plugins() ?? []).length === 0
                      ? 'Install a provider plugin first — its API keys and other settings appear here so you can add them.'
                      : 'The installed plugins declare no settings (nothing to configure).'
                }
                action={
                  pluginFilter() ? (
                    <Button variant="outline" size="sm" onClick={() => setPluginFilter('')}>
                      Show all settings
                    </Button>
                  ) : (
                    <Button to="/plugins" size="sm">
                      <Icon name="ph:plug" />
                      {(plugins() ?? []).length === 0 ? 'Install a plugin' : 'Open plugins'}
                    </Button>
                  )
                }
              />
            }
          >
            <DataTable
              columns={columns}
              data={list()}
              rowKey={(setting) => `${setting.plugin_key}:${setting.name}`}
              actions={(setting) => (
                <Button variant="outline" size="xs" onClick={() => openEditor(setting)}>
                  <Icon name="ph:pencil-simple" />
                  Edit
                </Button>
              )}
            />
          </Show>
        )}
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
          const plugin = (plugins() ?? []).find(
            (item) => item.id === updated.plugin_id || item.plugin_key === updated.plugin_key,
          );
          if (plugin && plugin.catalog_ttl_s > 0) {
            // A dynamic plugin with a required setting just set (or cleared) syncs in the
            // background; tell the operator and refresh the plugin state (D186).
            toast.info(`Sync started for ${plugin.slug} — the catalog refreshes in the background`);
            void refetchPlugins();
          } else {
            toast.success(`Saved ${updated.name}`);
          }
          mutate((items) =>
            items
              ? items.map((s) => (s.plugin_key === updated.plugin_key && s.name === updated.name ? updated : s))
              : items,
          );
          void refetch();
        }}
      />
      <div class="mt-4 mb-6">
        <UpdateAboutCard />
      </div>
      <p class="mt-3 text-xs text-muted-foreground">
        <Show when={fetchedAt()} fallback={<>Not loaded yet</>}>
          {(at) => (
            <>
              Last loaded {formatLocalTimestamp(at())} · UTC {formatUtcTimestamp(at())}
            </>
          )}
        </Show>{' '}
        · admin REST <code>/api/v1/admin/settings</code>
      </p>
    </div>
  );
}
