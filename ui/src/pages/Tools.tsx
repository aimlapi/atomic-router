import { For, Show, createMemo, createResource, createSignal } from 'solid-js';
import { PageHeader } from '../components/PageHeader';
import { PriceEditorDialog } from '../components/PriceEditor';
import { Badge } from '../components/ui/Badge';
import { Button } from '../components/ui/Button';
import { Dialog } from '../components/ui/Dialog';
import { Icon } from '../components/ui/Icon';
import { Input } from '../components/ui/Input';
import { Select } from '../components/ui/Select';
import { Spinner } from '../components/ui/Spinner';
import { EmptyState, ErrorState } from '../components/ui/States';
import { Table, TBody, TD, TH, THead, TR } from '../components/ui/Table';
import { adminApi, errorMessage } from '../lib/api';
import { formatPrice, formatRelative, formatSortPrice, prettyJson } from '../lib/format';
import { toast } from '../lib/toast';
import type { Price, SearchItem, ToolEntry } from '../lib/types';

export function Tools() {
  const [tools, { refetch }] = createResource(async () => (await adminApi.tools.list()).items);
  const [query, setQuery] = createSignal('');
  const [kind, setKind] = createSignal('');
  const [refreshing, setRefreshing] = createSignal(false);

  const [searchInput, setSearchInput] = createSignal('');
  const [searchQuery, setSearchQuery] = createSignal('');
  const [searchLimit, setSearchLimit] = createSignal(10);
  const [search, { refetch: rerunSearch }] = createResource(
    () => ({ q: searchQuery(), limit: searchLimit() }),
    async (key) => {
      if (!key.q.trim()) return [] as SearchItem[];
      return (await adminApi.tools.search(key.q, key.limit)).items;
    },
  );

  const [priceTarget, setPriceTarget] = createSignal<ToolEntry | null>(null);
  const [detailTarget, setDetailTarget] = createSignal<ToolEntry | null>(null);
  const [busyKey, setBusyKey] = createSignal<string | null>(null);

  const keyOf = (tool: ToolEntry) => `${tool.plugin_id}|${tool.kind}|${tool.local_name}`;

  const filtered = createMemo(() => {
    const q = query().trim().toLowerCase();
    return (tools() ?? []).filter((tool) => {
      if (kind() && tool.kind !== kind()) return false;
      if (!q) return true;
      return (
        tool.mcp_name.toLowerCase().includes(q) ||
        tool.local_name.toLowerCase().includes(q) ||
        tool.description.toLowerCase().includes(q) ||
        tool.plugin_key.toLowerCase().includes(q) ||
        tool.tags.some((tag) => tag.toLowerCase().includes(q))
      );
    });
  });

  const byName = createMemo(() => {
    const map = new Map<string, ToolEntry>();
    for (const tool of tools() ?? []) map.set(tool.mcp_name, tool);
    return map;
  });

  const refresh = async () => {
    setRefreshing(true);
    try {
      await refetch();
    } finally {
      setRefreshing(false);
    }
  };

  const submitSearch = () => {
    setSearchQuery(searchInput());
    if (searchQuery() === searchInput()) void rerunSearch();
  };

  const savePrice = async (price: Price) => {
    const target = priceTarget();
    if (!target) return;
    try {
      const updated = await adminApi.tools.setPrice(target.plugin_id, target.kind, target.local_name, price);
      toast.success(`Operator price set for ${updated.mcp_name}`);
      setPriceTarget(null);
      await refetch();
    } catch (err) {
      toast.error(errorMessage(err));
      throw err;
    }
  };

  const resetPrice = async (tool: ToolEntry) => {
    setBusyKey(keyOf(tool));
    try {
      await adminApi.tools.resetPrice(tool.plugin_id, tool.kind, tool.local_name);
      toast.success(`Reset ${tool.mcp_name} to the plugin price`);
      await refetch();
    } catch (err) {
      toast.error(errorMessage(err));
    } finally {
      setBusyKey(null);
    }
  };

  const operatorCount = () => (tools() ?? []).filter((t) => t.price_source === 'operator').length;

  return (
    <div>
      <PageHeader
        title="Tools & media"
        description={
          <>
            Opaque tool and media entries registered by plugins (MCP tools). <span class="font-medium text-foreground">{operatorCount()}</span>{' '}
            of {(tools() ?? []).length} entries carry an operator price override.
          </>
        }
        actions={
          <Button variant="outline" size="sm" loading={refreshing()} onClick={refresh}>
            <Icon name="refresh" />
            Refresh
          </Button>
        }
      />

      <div class="mb-6 rounded-xl border border-border bg-card p-3">
        <form
          class="flex flex-col gap-2 sm:flex-row"
          onSubmit={(event) => {
            event.preventDefault();
            submitSearch();
          }}
        >
          <div class="relative flex-1">
            <Icon name="search" class="absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted-foreground" />
            <Input
              class="pl-9"
              placeholder="Search the catalog with FTS5 (GET /tools/search?q=…)"
              value={searchInput()}
              onInput={(event) => setSearchInput(event.currentTarget.value)}
            />
          </div>
          <Select
            value={String(searchLimit())}
            onChange={(event) => {
              // Changing the resource source re-runs the search (when a query is set).
              setSearchLimit(Number(event.currentTarget.value));
            }}
            wrapperClass="sm:w-32"
          >
            <option value="10">limit 10</option>
            <option value="25">limit 25</option>
            <option value="50">limit 50</option>
          </Select>
          <Button type="submit">
            <Icon name="search" />
            Search
          </Button>
          <Show when={searchQuery().trim()}>
            <Button
              variant="ghost"
              onClick={() => {
                setSearchInput('');
                setSearchQuery('');
              }}
            >
              Clear
            </Button>
          </Show>
        </form>

        <Show when={searchQuery().trim()}>
          <div class="mt-4 border-t border-border pt-4">
            <div class="mb-2 flex items-center gap-2 text-xs font-semibold tracking-wide text-muted-foreground uppercase">
              <Icon name="search" class="size-3.5" />
              Ranked results for “{searchQuery()}” <span class="font-normal normal-case">(bm25 score, lower is better)</span>
            </div>
            <Show when={search.error}>
              <ErrorState error={search.error} onRetry={() => void rerunSearch()} />
            </Show>
            <Show when={search.loading}>
              <Spinner label="Searching…" class="py-4" />
            </Show>
            <Show when={search() && !search.loading}>
              <Show
                when={(search() ?? []).length > 0}
                fallback={<div class="py-3 text-sm text-muted-foreground">No catalog entries matched that query.</div>}
              >
                <div class="flex flex-col divide-y divide-border">
                  <For each={search()}>
                    {(item) => {
                      const entry = () => byName().get(item.name);
                      return (
                        <div class="flex items-start justify-between gap-3 py-2.5">
                          <div class="min-w-0">
                            <div class="flex flex-wrap items-center gap-2">
                              <span class="font-mono text-xs font-medium">{item.name}</span>
                              <Badge color="gray">score {item.score.toFixed(3)}</Badge>
                              <Badge color="brand">{formatSortPrice(item.sort_price)} / call</Badge>
                              <span class="text-[11px] text-muted-foreground">{item.plugin_id}</span>
                            </div>
                            <p class="mt-1 line-clamp-2 text-xs text-muted-foreground">{item.description}</p>
                          </div>
                          <Show when={entry()}>
                            {(tool) => (
                              <Button variant="outline" size="xs" onClick={() => setDetailTarget(tool())}>
                                Details
                              </Button>
                            )}
                          </Show>
                        </div>
                      );
                    }}
                  </For>
                </div>
              </Show>
            </Show>
          </div>
        </Show>
      </div>

      <div class="mb-3 flex flex-col gap-2 sm:flex-row sm:items-center">
        <div class="relative flex-1">
          <Icon name="search" class="absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted-foreground" />
          <Input
            placeholder="Filter catalog rows…"
            class="pl-9"
            value={query()}
            onInput={(event) => setQuery(event.currentTarget.value)}
          />
        </div>
        <Select value={kind()} onChange={(event) => setKind(event.currentTarget.value)} wrapperClass="sm:w-40">
          <option value="">All kinds</option>
          <option value="tool">tool</option>
          <option value="media">media</option>
        </Select>
      </div>

      <Show when={tools.error}>
        <ErrorState error={tools.error} onRetry={() => void refetch()} class="mb-4" />
      </Show>
      <Show when={tools.loading && !tools()}>
        <Spinner label="Loading tools…" />
      </Show>

      <Show when={tools()}>
        <Show
          when={filtered().length > 0}
          fallback={
            <EmptyState
              icon="wrench"
              title={(tools() ?? []).length === 0 ? 'No tools or media entries' : 'No entries match the filter'}
              description={
                (tools() ?? []).length === 0
                  ? 'Install a plugin that declares opaque tool/media entries (fal, monid, hirebase, aimlapi…).'
                  : 'Clear the filter or change the kind to see all entries.'
              }
              action={
                (tools() ?? []).length > 0 ? (
                  <Button
                    variant="outline"
                    size="sm"
                    onClick={() => {
                      setQuery('');
                      setKind('');
                    }}
                  >
                    Clear filters
                  </Button>
                ) : undefined
              }
            />
          }
        >
          <Table>
            <THead>
              <TR class="border-0">
                <TH>MCP name</TH>
                <TH>Kind</TH>
                <TH>Plugin</TH>
                <TH>Description</TH>
                <TH>Price</TH>
                <TH class="text-right">Sort price</TH>
                <TH>Refreshed</TH>
                <TH class="text-right">Actions</TH>
              </TR>
            </THead>
            <TBody>
              <For each={filtered()}>
                {(tool) => (
                  <TR>
                    <TD>
                      <button
                        type="button"
                        class="text-left font-mono text-xs font-medium hover:text-brand hover:underline"
                        onClick={() => setDetailTarget(tool)}
                      >
                        {tool.mcp_name}
                      </button>
                      <Show when={tool.tags.length > 0}>
                        <div class="mt-1 flex flex-wrap gap-1">
                          <For each={tool.tags.slice(0, 4)}>{(tag) => <Badge color="gray">{tag}</Badge>}</For>
                        </div>
                      </Show>
                    </TD>
                    <TD>
                      <Badge color={tool.kind === 'media' ? 'amber' : 'brand'}>{tool.kind}</Badge>
                    </TD>
                    <TD class="max-w-[170px]">
                      <div class="truncate text-xs text-muted-foreground" title={tool.plugin_key}>
                        {tool.plugin_key}
                      </div>
                    </TD>
                    <TD class="max-w-[360px]">
                      <p class="line-clamp-2 text-xs text-muted-foreground">{tool.description}</p>
                    </TD>
                    <TD class="max-w-[280px]">
                      <div class="text-xs">{formatPrice(tool.price)}</div>
                      <div class="mt-1 flex items-center gap-1.5">
                        <Badge color={tool.price_source === 'operator' ? 'amber' : 'gray'}>{tool.price_source}</Badge>
                        <Show when={tool.price_source === 'operator'}>
                          <span class="text-[11px] text-muted-foreground">plugin: {formatPrice(tool.plugin_price)}</span>
                        </Show>
                      </div>
                    </TD>
                    <TD class="text-right whitespace-nowrap tabular-nums">{formatSortPrice(tool.sort_price)}</TD>
                    <TD class="whitespace-nowrap text-xs text-muted-foreground">{formatRelative(tool.refreshed_at)}</TD>
                    <TD class="text-right">
                      <div class="flex items-center justify-end gap-1">
                        <Button variant="outline" size="xs" onClick={() => setPriceTarget(tool)}>
                          <Icon name="dollar" />
                          Price
                        </Button>
                        <Show when={tool.price_source === 'operator'}>
                          <Button
                            variant="ghost"
                            size="xs"
                            loading={busyKey() === keyOf(tool)}
                            onClick={() => void resetPrice(tool)}
                            title="Reset to plugin price"
                          >
                            <Icon name="refresh" />
                            Reset
                          </Button>
                        </Show>
                      </div>
                    </TD>
                  </TR>
                )}
              </For>
            </TBody>
          </Table>
        </Show>
      </Show>

      <PriceEditorDialog
        open={priceTarget() !== null}
        title={`Set price — ${priceTarget()?.mcp_name ?? ''}`}
        subtitle={
          priceTarget()
            ? `${priceTarget()!.plugin_id} · ${priceTarget()!.kind} · ${priceTarget()!.local_name}`
            : ''
        }
        initial={priceTarget()?.price ?? null}
        pluginPrice={priceTarget()?.plugin_price ?? null}
        onClose={() => setPriceTarget(null)}
        onSave={savePrice}
      />

      <Dialog
        open={detailTarget() !== null}
        onClose={() => setDetailTarget(null)}
        title={detailTarget()?.mcp_name}
        description={detailTarget()?.description}
        class="max-w-3xl"
      >
        <Show when={detailTarget()}>
          {(tool) => (
            <div class="flex flex-col gap-4 text-sm">
              <div class="grid grid-cols-1 gap-2 rounded-lg border border-border bg-muted/30 p-3 text-xs sm:grid-cols-2">
                <div>
                  <span class="text-muted-foreground">plugin_id: </span>
                  <span class="font-mono">{tool().plugin_id}</span>
                </div>
                <div>
                  <span class="text-muted-foreground">local_name: </span>
                  <span class="font-mono">{tool().local_name}</span>
                </div>
                <div>
                  <span class="text-muted-foreground">kind: </span>
                  <span>{tool().kind}</span>
                </div>
                <div>
                  <span class="text-muted-foreground">price_source: </span>
                  <span>{tool().price_source}</span>
                </div>
                <div class="sm:col-span-2">
                  <span class="text-muted-foreground">price: </span>
                  <span>{formatPrice(tool().price)}</span>
                </div>
              </div>
              <div>
                <div class="mb-1.5 text-xs font-semibold tracking-wide text-muted-foreground uppercase">Input schema</div>
                <pre class="custom-scrollbar max-h-64 overflow-auto rounded-lg border border-border bg-card p-3 font-mono text-xs">
                  {prettyJson(tool().input_schema)}
                </pre>
              </div>
              <Show when={tool().output_schema}>
                <div>
                  <div class="mb-1.5 text-xs font-semibold tracking-wide text-muted-foreground uppercase">Output schema</div>
                  <pre class="custom-scrollbar max-h-64 overflow-auto rounded-lg border border-border bg-card p-3 font-mono text-xs">
                    {prettyJson(tool().output_schema)}
                  </pre>
                </div>
              </Show>
            </div>
          )}
        </Show>
      </Dialog>
    </div>
  );
}
