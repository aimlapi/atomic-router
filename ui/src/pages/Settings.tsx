import { A } from '@solidjs/router';
import { For, Show, createResource, createSignal } from 'solid-js';
import { PageHeader } from '../components/PageHeader';
import { SettingEditorDialog } from '../components/SettingEditor';
import { Badge } from '../components/ui/Badge';
import { Button } from '../components/ui/Button';
import { Icon } from '../components/ui/Icon';
import { Select } from '../components/ui/Select';
import { Spinner } from '../components/ui/Spinner';
import { EmptyState, ErrorState } from '../components/ui/States';
import { Switch } from '../components/ui/Switch';
import { Table, TBody, TD, TH, THead, TR } from '../components/ui/Table';
import { adminApi } from '../lib/api';
import { formatRelative } from '../lib/format';
import { pluginHelp, pluginLabel } from '../lib/pluginHelp';
import { toast } from '../lib/toast';
import type { Plugin, Setting } from '../lib/types';

export function Settings() {
  const [pluginFilter, setPluginFilter] = createSignal('');
  const [reveal, setReveal] = createSignal(false);
  const [editing, setEditing] = createSignal<Setting | null>(null);
  const [editorOpen, setEditorOpen] = createSignal(false);
  const [refreshing, setRefreshing] = createSignal(false);

  const [plugins, { refetch: refetchPlugins }] = createResource(async () => (await adminApi.plugins.list()).items as Plugin[]);

  const [settings, { refetch, mutate }] = createResource(
    () => ({ plugin: pluginFilter(), reveal: reveal() }),
    async (key) => (await adminApi.settings.list(key.plugin || undefined, key.reveal)).items,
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

  return (
    <div>
      <PageHeader
        title="Settings"
        description={
          <>
            Operator values for plugin-declared settings. Secret values are masked unless reveal is on; clearing a value
            falls back to the plugin default.
            <Show when={rows().length > 0}>
              <span class="ml-2 inline-flex items-center gap-1">
                <Badge color={unsetRequired() > 0 ? 'amber' : 'green'}>{unsetRequired()} required unset</Badge>
              </span>
            </Show>
          </>
        }
        actions={
          <Button variant="outline" size="sm" loading={refreshing()} onClick={refresh}>
            <Icon name="refresh" />
            Refresh
          </Button>
        }
      />

      <div class="mb-4 flex flex-col gap-3 rounded-xl border border-border bg-card p-3 sm:flex-row sm:items-center">
        <div class="flex flex-1 flex-col gap-1">
          <span class="text-xs font-medium text-muted-foreground">Plugin</span>
          <Select
            value={pluginFilter()}
            onChange={(event) => setPluginFilter(event.currentTarget.value)}
            wrapperClass="sm:w-72"
          >
            <option value="">All plugins</option>
            <For each={plugins() ?? []}>{(plugin) => <option value={plugin.id}>{pluginLabel(plugin)}</option>}</For>
          </Select>
        </div>
        <div class="flex items-center gap-2 sm:pt-5">
          <Switch checked={reveal()} onChange={setReveal} label="Reveal secrets" />
          <span class="text-sm">
            Reveal secrets <span class="text-xs text-muted-foreground">(?reveal=true)</span>
          </span>
        </div>
      </div>

      <div class="mb-4 rounded-xl border border-border bg-card p-3 text-sm">
        <div class="flex items-center gap-2 font-medium">
          <Icon name="key" class="size-4 text-brand" />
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
        <Spinner label="Loading settings…" />
      </Show>

      <Show when={settings()}>
        {(list) => (
          <Show
            when={list().length > 0}
            fallback={
              <EmptyState
                icon="sliders"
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
                    <A href="/plugins">
                      <Button size="sm">
                        <Icon name="plug" />
                        {(plugins() ?? []).length === 0 ? 'Install a plugin' : 'Open plugins'}
                      </Button>
                    </A>
                  )
                }
              />
            }
          >
            <Table>
              <THead>
                <TR class="border-0">
                  <TH>Plugin</TH>
                  <TH>Name</TH>
                  <TH>Kind</TH>
                  <TH>Required</TH>
                  <TH>Value</TH>
                  <TH>Default</TH>
                  <TH>Description</TH>
                  <TH class="text-right">Actions</TH>
                </TR>
              </THead>
              <TBody>
                <For each={list()}>
                  {(setting) => (
                    <TR>
                      <TD class="max-w-[240px]">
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
                                {(help) => (
                                  <div class="text-xs text-muted-foreground">{help().purpose}</div>
                                )}
                              </Show>
                              <div
                                class="truncate font-mono text-[11px] text-muted-foreground"
                                title={setting.plugin_id}
                              >
                                {setting.plugin_key}
                              </div>
                            </>
                          )}
                        </Show>
                      </TD>
                      <TD class="font-mono text-xs">{setting.name}</TD>
                      <TD>
                        <Badge color={setting.kind === 'secret' ? 'amber' : 'gray'}>{setting.kind}</Badge>
                      </TD>
                      <TD>
                        <Show when={setting.required} fallback={<span class="text-muted-foreground">no</span>}>
                          <Badge color="blue">required</Badge>
                        </Show>
                      </TD>
                      <TD class="max-w-[220px] truncate font-mono text-xs">
                        <Show when={setting.value !== null} fallback={<span class="text-muted-foreground">unset</span>}>
                          {setting.value}
                        </Show>
                      </TD>
                      <TD class="max-w-[180px] truncate font-mono text-xs text-muted-foreground">
                        {setting.default ?? '—'}
                      </TD>
                      <TD class="max-w-[280px] text-xs text-muted-foreground">
                        {setting.description ?? '—'}
                        <Show when={pluginFor(setting) && pluginHelp(pluginFor(setting)!)}>
                          {(help) => (
                            <div class="mt-1">
                              <Show
                                when={help().keyUrl}
                                fallback={<span>Get the key: {help().keyHelp}</span>}
                              >
                                <a
                                  href={help().keyUrl}
                                  target="_blank"
                                  rel="noreferrer noopener"
                                  class="inline-flex items-center gap-1 font-medium text-brand hover:underline"
                                >
                                  Get the key: {help().keyHelp}
                                  <Icon name="external" class="size-3" />
                                </a>
                              </Show>
                              <div class="mt-0.5">{help().data}</div>
                            </div>
                          )}
                        </Show>
                      </TD>
                      <TD class="text-right">
                        <Button variant="outline" size="xs" onClick={() => openEditor(setting)}>
                          <Icon name="pencil" />
                          Edit
                        </Button>
                      </TD>
                    </TR>
                  )}
                </For>
              </TBody>
            </Table>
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
          mutate((items) => (items ? items.map((s) => (s.plugin_key === updated.plugin_key && s.name === updated.name ? updated : s)) : items));
          void refetch();
        }}
      />
      <p class="mt-3 text-xs text-muted-foreground">
        Last fetched {formatRelative(Date.now())} · admin REST <code>/api/v1/admin/settings</code>
      </p>
    </div>
  );
}
