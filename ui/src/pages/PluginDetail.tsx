import { A, useNavigate, useParams } from '@solidjs/router';
import { For, Show, createEffect, createResource, createSignal, onCleanup } from 'solid-js';
import { DependencyBadges } from '../components/DependencyBadges';
import { PageHeader } from '../components/PageHeader';
import { PluginHelpCard } from '../components/PluginHelpCard';
import { RemovePluginDialog } from '../components/RemovePluginDialog';
import { SettingEditorDialog } from '../components/SettingEditor';
import { Badge } from '../components/ui/Badge';
import { Button } from '../components/ui/Button';
import { Card, CardContent, CardHeader, CardTitle } from '../components/ui/Card';
import { CopyButton } from '../components/ui/CopyButton';
import { Icon } from '../components/ui/Icon';
import { Spinner } from '../components/ui/Spinner';
import { EmptyState, ErrorState } from '../components/ui/States';
import { Table, TBody, TD, TH, THead, TR } from '../components/ui/Table';
import { Tabs } from '../components/ui/Tabs';
import { adminApi, errorDependents, errorMessage } from '../lib/api';
import { formatPrice, formatRelative, formatTimestamp, formatTtl, prettyJson } from '../lib/format';
import { pluginHelp, pluginLabel } from '../lib/pluginHelp';
import { surfaceColor } from '../lib/status';
import { toast } from '../lib/toast';
import type { Setting } from '../lib/types';
import {
  SYNC_POLL_MS,
  catalogCountsLabel,
  catalogState,
  needsSettingsMessage,
  pluginDependents,
  pluginStatusColor,
  refreshTooltip,
} from '../lib/status';

function InfoRow(props: { label: string; children: any; mono?: boolean; title?: string }) {
  return (
    <div class="flex flex-col gap-0.5 border-b border-border py-2.5 last:border-0 sm:flex-row sm:items-start sm:gap-4">
      <div class="w-36 shrink-0 text-xs font-medium tracking-wide text-muted-foreground uppercase">{props.label}</div>
      <div class={`min-w-0 flex-1 break-all text-sm ${props.mono ? 'font-mono text-xs' : ''}`}>{props.children}</div>
    </div>
  );
}

export function PluginDetail() {
  const params = useParams();
  const navigate = useNavigate();
  // @solidjs/router keeps the path param percent-encoded; the admin API expects the raw id
  // (it percent-decodes path segments once itself).
  const pluginId = () => decodeURIComponent(params.id ?? '');
  const requestedTab = new URLSearchParams(window.location.search).get('tab');
  const [tab, setTab] = createSignal(
    requestedTab && ['models', 'entries', 'skills', 'settings', 'descriptor'].includes(requestedTab)
      ? requestedTab
      : 'models',
  );
  const [busy, setBusy] = createSignal(false);
  const [removeOpen, setRemoveOpen] = createSignal(false);
  const [removeDependents, setRemoveDependents] = createSignal<string[]>([]);
  const [removeError, setRemoveError] = createSignal<Error | null>(null);
  const [editing, setEditing] = createSignal<Setting | null>(null);
  const [editorOpen, setEditorOpen] = createSignal(false);

  const [data, { refetch }] = createResource(
    pluginId,
    async (id) => {
      const [detail, settings] = await Promise.all([
        adminApi.plugins.get(id),
        adminApi.settings.list(id).then((r) => r.items).catch(() => [] as Setting[]),
      ]);
      return { ...detail, settingRows: settings };
    },
  );

  const syncState = () => {
    const plugin = data()?.plugin;
    return plugin ? catalogState(plugin) : null;
  };
  const syncing = () => syncState() === 'syncing';
  const syncActive = () => busy() || syncing();
  const [elapsed, setElapsed] = createSignal(0);

  // Elapsed-seconds feedback while a sync runs (fal ~44 s, monid ~80 s, D186).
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
    } catch (err) {
      toast.error(errorMessage(err));
      await refetch();
    } finally {
      setBusy(false);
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
      else toast.error(errorMessage(err));
      setRemoveError(err instanceof Error ? err : new Error(errorMessage(err)));
    } finally {
      setBusy(false);
    }
  };

  const openSetting = (setting: Setting) => {
    setEditing(setting);
    setEditorOpen(true);
  };

  return (
    <div>
      <A href="/plugins" class="mb-3 inline-flex items-center gap-1.5 text-sm text-muted-foreground hover:text-foreground">
        <Icon name="arrow-left" class="size-4" />
        Plugins
      </A>

      <Show when={data.error}>
        <ErrorState error={data.error} onRetry={() => void refetch()} class="mb-4" />
      </Show>

      <Show when={data.loading && !data()}>
        <Spinner label="Loading plugin…" />
      </Show>

      <Show when={data()}>
        {(detail) => {
          const plugin = () => detail().plugin;
          const descriptor = () => detail().descriptor;
          const models = () => descriptor()?.models ?? [];
          const entries = () => descriptor()?.entries ?? [];
          const skills = () => descriptor()?.skills ?? [];
          const settingRows = () => detail().settingRows;
          const help = () => pluginHelp(plugin());
          return (
            <>
              <PageHeader
                title={pluginLabel(plugin())}
                eyebrow={
                  <div class="mb-1 flex flex-wrap items-center gap-2">
                    <Badge color={pluginStatusColor(plugin().status)}>{plugin().status}</Badge>
                    <Badge color={plugin().source === 'github' ? 'blue' : 'gray'}>{plugin().source}</Badge>
                    <span class="font-mono text-xs text-muted-foreground">{plugin().id}</span>
                    <CopyButton value={plugin().id} label="Copy plugin id" />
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
                    <Button
                      variant="outline"
                      size="sm"
                      loading={syncActive()}
                      onClick={() => void refresh()}
                      title={refreshTooltip(plugin())}
                    >
                      <Icon name="refresh" />
                      {plugin().catalog_ttl_s > 0 ? 'Sync now' : 'Refresh'}
                    </Button>
                    <Button variant="danger" size="sm" onClick={() => void openRemove()}>
                      <Icon name="trash" />
                      Remove
                    </Button>
                  </>
                }
              />

              <Show when={help()}>{(value) => <PluginHelpCard help={value()} />}</Show>

              <Show when={plugin().status_error}>
                <div class="mb-4 flex items-start gap-2 rounded-xl border border-destructive/40 bg-destructive/5 px-4 py-3 text-sm">
                  <Icon name="alert" class="mt-0.5 size-4 text-destructive" />
                  <div>
                    <div class="font-semibold text-destructive">Status error</div>
                    <div class="mt-0.5 break-words text-foreground">{plugin().status_error}</div>
                  </div>
                </div>
              </Show>

              <Show when={syncState() === 'needs-settings'}>
                <div class="mb-4 flex flex-wrap items-center gap-3 rounded-xl border border-warning/40 bg-warning/10 px-4 py-3 text-sm">
                  <Icon name="alert" class="size-4 shrink-0 text-warning" />
                  <div class="min-w-0 flex-1">
                    <div class="font-semibold text-foreground">{needsSettingsMessage(plugin())}</div>
                    <div class="mt-0.5 text-muted-foreground">
                      Required settings unset:{' '}
                      <span class="font-mono">{plugin().missing_settings.join(', ')}</span>. Only the static baseline is
                      in the catalog until they are set.
                    </div>
                  </div>
                  <Button size="sm" onClick={() => setTab('settings')}>
                    <Icon name="sliders" />
                    Open settings
                  </Button>
                </div>
              </Show>

              <Show when={syncActive()}>
                <div class="mb-4 flex items-start gap-2 rounded-xl border border-brand/40 bg-brand/5 px-4 py-3 text-sm">
                  <Spinner class="size-4 shrink-0 py-0" />
                  <div>
                    <div class="font-semibold text-brand">
                      Syncing catalog…{elapsed() > 0 ? ` ${elapsed()}s` : ''}
                    </div>
                    <div class="mt-0.5 text-muted-foreground">
                      Sync now runs <code>sync()</code> then <code>describe()</code>. Large catalogs can take about a
                      minute (fal ~44 s, monid ~80 s); this page refreshes automatically.
                    </div>
                  </div>
                </div>
              </Show>

              <Show when={plugin().sync_error}>
                <div class="mb-4 flex items-start gap-2 rounded-xl border border-warning/40 bg-warning/10 px-4 py-3 text-sm">
                  <Icon name="alert" class="mt-0.5 size-4 text-warning" />
                  <div>
                    <div class="font-semibold text-warning">Sync error</div>
                    <div class="mt-0.5 break-words text-foreground">{plugin().sync_error}</div>
                  </div>
                </div>
              </Show>

              <Card class="mb-6">
                <CardHeader>
                  <CardTitle>Plugin record</CardTitle>
                </CardHeader>
                <CardContent>
                  <div class="grid grid-cols-1 gap-x-8 lg:grid-cols-2">
                    <div>
                      <InfoRow label="Plugin key" mono>{plugin().plugin_key}</InfoRow>
                      <InfoRow label="Slug" mono>{plugin().slug}</InfoRow>
                      <InfoRow label="Source ref" mono>{plugin().source_ref}</InfoRow>
                      <InfoRow label="Version">{plugin().version ?? '— (local)'}</InfoRow>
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
                          <CopyButton value={plugin().sha256} label="Copy sha256" />
                        </span>
                      </InfoRow>
                      <InfoRow label="Hosts">
                        <Show when={plugin().hosts.length > 0} fallback={<span class="text-muted-foreground">none</span>}>
                          <div class="flex flex-wrap gap-1.5">
                            <For each={plugin().hosts}>{(host) => <Badge color="gray">{host}</Badge>}</For>
                          </div>
                        </Show>
                      </InfoRow>
                      <InfoRow label="Installed" title={formatTimestamp(plugin().installed_at)}>
                        {formatTimestamp(plugin().installed_at)} <span class="text-muted-foreground">({formatRelative(plugin().installed_at)})</span>
                      </InfoRow>
                      <InfoRow label="Updated">
                        {formatTimestamp(plugin().updated_at)} <span class="text-muted-foreground">({formatRelative(plugin().updated_at)})</span>
                      </InfoRow>
                      <InfoRow label="Described">
                        {plugin().described_at ? formatTimestamp(plugin().described_at) : '—'}
                      </InfoRow>
                      <InfoRow label="Catalog">
                        <Show when={plugin().catalog_ttl_s > 0} fallback={<span class="text-muted-foreground">static (no sync)</span>}>
                          <Badge color="blue">dynamic</Badge>{' '}
                          <span class="text-muted-foreground">
                            TTL {formatTtl(plugin().catalog_ttl_s)} ({plugin().catalog_ttl_s} s)
                          </span>
                        </Show>
                        <div class="mt-0.5 text-xs text-muted-foreground">{catalogCountsLabel(plugin())}</div>
                      </InfoRow>
                      <InfoRow label="Last sync">
                        <Show when={plugin().catalog_ttl_s > 0} fallback={<span class="text-muted-foreground">—</span>}>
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
                          <span class="font-mono text-xs text-warning">{plugin().missing_settings.join(', ')}</span>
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
                </CardContent>
              </Card>

              <Tabs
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
                <Show
                  when={models().length > 0}
                  fallback={
                    <EmptyState
                      icon="cpu"
                      title="No models in the descriptor"
                      description={
                        descriptor() === null
                          ? 'The plugin is incompatible, so there is no descriptor to show.'
                          : 'This plugin declares no standardized-surface models.'
                      }
                    />
                  }
                >
                  <Table>
                    <THead>
                      <TR class="border-0">
                        <TH>Declared name</TH>
                        <TH>Surface</TH>
                        <TH>Capabilities</TH>
                        <TH>Plugin price</TH>
                      </TR>
                    </THead>
                    <TBody>
                      <For each={models()}>
                        {(model) => (
                          <TR>
                            <TD class="font-mono text-xs">{model.declared_name}</TD>
                            <TD>
                              <Badge color={surfaceColor(model.surface)}>{model.surface}</Badge>
                            </TD>
                            <TD>
                              <div class="flex flex-wrap gap-1">
                                <For each={model.capabilities ?? []}>
                                  {(capability) => <Badge color="gray">{capability}</Badge>}
                                </For>
                              </div>
                            </TD>
                            <TD class="max-w-[340px] text-xs text-muted-foreground">{formatPrice(model.price)}</TD>
                          </TR>
                        )}
                      </For>
                    </TBody>
                  </Table>
                </Show>
              </Show>

              <Show when={tab() === 'entries'}>
                <Show
                  when={entries().length > 0}
                  fallback={
                    <EmptyState
                      icon="wrench"
                      title="No tools or media entries"
                      description="Opaque entries declared by this plugin's descriptor show up here."
                    />
                  }
                >
                  <Table>
                    <THead>
                      <TR class="border-0">
                        <TH>Name</TH>
                        <TH>Kind</TH>
                        <TH>Description</TH>
                        <TH>Tags</TH>
                        <TH>Price</TH>
                      </TR>
                    </THead>
                    <TBody>
                      <For each={entries()}>
                        {(entry) => (
                          <TR>
                            <TD class="font-mono text-xs">{entry.manifest?.name}</TD>
                            <TD>
                              <Badge color={entry.kind === 'media' ? 'amber' : 'brand'}>{entry.kind}</Badge>
                            </TD>
                            <TD class="max-w-[420px] text-sm text-muted-foreground">{entry.manifest?.description}</TD>
                            <TD>
                              <div class="flex flex-wrap gap-1">
                                <For each={entry.manifest?.tags ?? []}>
                                  {(tag) => <Badge color="gray">{tag}</Badge>}
                                </For>
                              </div>
                            </TD>
                            <TD class="max-w-[240px] text-xs text-muted-foreground">{formatPrice(entry.manifest?.price)}</TD>
                          </TR>
                        )}
                      </For>
                    </TBody>
                  </Table>
                </Show>
              </Show>

              <Show when={tab() === 'skills'}>
                <Show
                  when={skills().length > 0}
                  fallback={
                    <EmptyState
                      icon="book"
                      title="No skills bundled"
                      description="Skills are served over MCP at skill://<owner>/<skill>/SKILL.md."
                    />
                  }
                >
                  <div class="flex flex-col gap-4">
                    <For each={skills()}>
                      {(skill) => (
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
                                      {file.path} · {file.contents.length} chars
                                    </summary>
                                    <pre class="custom-scrollbar max-h-80 overflow-auto border-t border-border p-3 text-xs whitespace-pre-wrap">
                                      {file.contents}
                                    </pre>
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
              </Show>

              <Show when={tab() === 'settings'}>
                <Show
                  when={settingRows().length > 0}
                  fallback={
                    <EmptyState
                      icon="sliders"
                      title="No settings declared"
                      description="The plugin's descriptor declares no settings."
                    />
                  }
                >
                  <Table>
                    <THead>
                      <TR class="border-0">
                        <TH>Name</TH>
                        <TH>Kind</TH>
                        <TH>Required</TH>
                        <TH>Value</TH>
                        <TH>Default</TH>
                        <TH>Description</TH>
                        <TH />
                      </TR>
                    </THead>
                    <TBody>
                      <For each={settingRows()}>
                        {(setting) => (
                          <TR>
                            <TD class="font-mono text-xs">{setting.name}</TD>
                            <TD>
                              <Badge color={setting.kind === 'secret' ? 'amber' : 'gray'}>{setting.kind}</Badge>
                            </TD>
                            <TD>{setting.required ? 'yes' : 'no'}</TD>
                            <TD class="max-w-[240px] truncate font-mono text-xs">
                              {setting.value === null ? (
                                <span class="text-muted-foreground">unset</span>
                              ) : (
                                setting.value
                              )}
                            </TD>
                            <TD class="max-w-[180px] truncate font-mono text-xs text-muted-foreground">
                              {setting.default ?? '—'}
                            </TD>
                            <TD class="max-w-[280px] text-xs text-muted-foreground">{setting.description ?? '—'}</TD>
                            <TD class="text-right">
                              <Button variant="outline" size="xs" onClick={() => openSetting(setting)}>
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
              </Show>

              <Show when={tab() === 'descriptor'}>
                <Show
                  when={descriptor()}
                  fallback={
                    <EmptyState
                      icon="package"
                      title="No descriptor"
                      description="Incompatible plugins store no descriptor (descriptor is null)."
                    />
                  }
                >
                  <pre class="custom-scrollbar max-h-[560px] overflow-auto rounded-xl border border-border bg-card p-4 font-mono text-xs">
                    {prettyJson(descriptor())}
                  </pre>
                </Show>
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
