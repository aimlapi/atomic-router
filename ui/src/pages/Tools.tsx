import { For, Show, createMemo, createResource, createSignal, onCleanup } from 'solid-js';
import { DocsLink } from '../components/DocsLink';
import { PageHeader } from '../components/PageHeader';
import { PriceEditorDialog } from '../components/PriceEditor';
import { Badge, Button, DataTable, Dialog, EmptyState, ErrorState, Icon, Input, Select, Spinner, type Column } from '../uikit';
import { adminApi, errorText } from '../lib/api';
import { formatPrice, formatRelative, formatSortPrice, prettyJson } from '../lib/format';
import { toast } from '../lib/toast';
import type { Price, SearchItem, ToolEntry } from '../lib/types';

const PAGE_SIZE = 100;

export function Tools() {
  // D299: 100-row server pages (cursor stack) of summary rows; schemas load lazily.
  const [query, setQuery] = createSignal('');
  const [filterInput, setFilterInput] = createSignal('');
  const [kind, setKind] = createSignal('');
  const [cursors, setCursors] = createSignal<(string | null)[]>([null]);
  const [pageIndex, setPageIndex] = createSignal(0);
  const [refreshing, setRefreshing] = createSignal(false);

  const cursor = createMemo(() => cursors()[pageIndex()] ?? undefined);
  const [tools, { refetch }] = createResource(
    () => ({ cursor: cursor(), q: query().trim() }),
    async (key) =>
      adminApi.tools.list({
        limit: PAGE_SIZE,
        cursor: key.cursor,
        fields: 'summary',
        q: key.q || undefined,
      }),
  );
  const total = () => tools()?.total ?? 0;
  const nextCursor = () => tools()?.next_cursor ?? null;
  const pageStart = () => (total() === 0 ? 0 : pageIndex() * PAGE_SIZE + 1);
  const pageEnd = () =>
    total() === 0 ? 0 : pageStart() + (tools()?.items.length ?? 0) - 1;

  let filterTimer: ReturnType<typeof setTimeout> | undefined;
  onCleanup(() => {
    if (filterTimer) clearTimeout(filterTimer);
  });
  const applyFilter = (value: string) => {
    setQuery(value);
    setPageIndex(0);
    setCursors([null]);
  };
  const onFilterInput = (value: string) => {
    setFilterInput(value);
    if (filterTimer) clearTimeout(filterTimer);
    filterTimer = setTimeout(() => applyFilter(value), 250);
  };
  const goNext = () => {
    const next = nextCursor();
    if (!next) return;
    const stack = cursors();
    if (stack.length > pageIndex() + 1) {
      setPageIndex(pageIndex() + 1);
    } else {
      setCursors([...stack, next]);
      setPageIndex(pageIndex() + 1);
    }
  };
  const goPrev = () => {
    if (pageIndex() > 0) setPageIndex(pageIndex() - 1);
  };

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
  const [detailFull, setDetailFull] = createSignal<ToolEntry | null>(null);
  const [busyKey, setBusyKey] = createSignal<string | null>(null);

  const keyOf = (tool: ToolEntry) => `${tool.plugin_id}|${tool.kind}|${tool.local_name}`;

  const filtered = createMemo(() => {
    const list = tools()?.items ?? [];
    const selectedKind = kind();
    return selectedKind ? list.filter((tool) => tool.kind === selectedKind) : list;
  });

  /** Fetches the full row (with schemas) for one entry by its `mcp_name`. */
  const loadFullEntry = async (mcpName: string): Promise<ToolEntry | null> => {
    try {
      const response = await adminApi.tools.list({ q: mcpName, limit: 50, fields: 'full' });
      return response.items.find((item) => item.mcp_name === mcpName) ?? null;
    } catch {
      return null;
    }
  };
  const openDetail = async (tool: ToolEntry) => {
    setDetailTarget(tool);
    if (tool.input_schema !== undefined) {
      setDetailFull(tool);
      return;
    }
    setDetailFull(null);
    const full = await loadFullEntry(tool.mcp_name);
    if (full && detailTarget()?.mcp_name === tool.mcp_name) setDetailFull(full);
  };
  const openDetailByName = async (mcpName: string) => {
    const full = await loadFullEntry(mcpName);
    if (full) {
      setDetailTarget(full);
      setDetailFull(full);
    }
  };
  const detail = () => detailFull() ?? detailTarget();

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
      toast.error(errorText(err));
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
      toast.error(errorText(err));
    } finally {
      setBusyKey(null);
    }
  };

  const operatorCount = () => (tools()?.items ?? []).filter((t) => t.price_source === 'operator').length;

  const columns: Column<ToolEntry>[] = [
    {
      name: 'mcp_name',
      label: 'MCP name',
      render: (tool) => (
        <>
          <button
            type="button"
            class="text-left font-mono text-xs font-medium hover:text-brand hover:underline"
            onClick={() => void openDetail(tool)}
          >
            {tool.mcp_name}
          </button>
          <Show when={tool.tags.length > 0}>
            <div class="mt-1 flex flex-wrap gap-1">
              <For each={tool.tags.slice(0, 4)}>{(tag) => <Badge color="gray">{tag}</Badge>}</For>
            </div>
          </Show>
        </>
      ),
    },
    {
      name: 'kind',
      label: 'Kind',
      render: (tool) => <Badge color={tool.kind === 'media' ? 'amber' : 'brand'}>{tool.kind}</Badge>,
    },
    {
      name: 'plugin_key',
      label: 'Plugin',
      render: (tool) => (
        <div class="max-w-[170px] truncate text-xs text-muted-foreground" title={tool.plugin_key}>
          {tool.plugin_key}
        </div>
      ),
    },
    {
      name: 'description',
      label: 'Description',
      render: (tool) => <p class="line-clamp-2 max-w-[360px] text-xs text-muted-foreground">{tool.description}</p>,
    },
    {
      name: 'price',
      label: 'Price',
      render: (tool) => (
        <div class="max-w-[280px]">
          <div class="text-xs">{formatPrice(tool.price)}</div>
          <div class="mt-1 flex items-center gap-1.5">
            <Badge color={tool.price_source === 'operator' ? 'amber' : 'gray'}>{tool.price_source}</Badge>
            <Show when={tool.price_source === 'operator'}>
              <span class="text-[11px] text-muted-foreground">plugin: {formatPrice(tool.plugin_price)}</span>
            </Show>
          </div>
        </div>
      ),
    },
    {
      name: 'sort_price',
      label: 'Sort price',
      align: 'right',
      render: (tool) => <span class="tabular-nums">{formatSortPrice(tool.sort_price)}</span>,
    },
    {
      name: 'refreshed_at',
      label: 'Refreshed',
      render: (tool) => <span class="text-xs text-muted-foreground">{formatRelative(tool.refreshed_at)}</span>,
    },
  ];

  return (
    <div>
      <PageHeader
        title="Tools & media"
        description={
          <>
            Opaque tool and media entries registered by plugins (MCP tools).{' '}
            <span class="font-medium text-foreground">{operatorCount()}</span> of this page's rows carry an operator
            price override ({total()} entries in the catalog).{' '}
            <DocsLink to="tools">Tools &amp; media →</DocsLink>{' '}
            <DocsLink to="media">fal media →</DocsLink>{' '}
            <DocsLink to="records">Prices &amp; budgets →</DocsLink>
          </>
        }
        actions={
          <Button variant="outline" size="sm" loading={refreshing()} onClick={refresh}>
            <Icon name="ph:arrow-clockwise" />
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
            <Icon name="ph:magnifying-glass" class="absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted-foreground" />
            <Input
              class="pl-9"
              placeholder="Search tools and media by name or description…"
              value={searchInput()}
              onInput={(event) => setSearchInput(event.currentTarget.value)}
            />
          </div>
          <Select
            value={String(searchLimit())}
            items={[
              { label: 'limit 10', value: '10' },
              { label: 'limit 25', value: '25' },
              { label: 'limit 50', value: '50' },
            ]}
            onValueChange={(value) => setSearchLimit(Number(value))}
            class="sm:w-32"
            ariaLabel="Search limit"
          />
          <Button type="submit">
            <Icon name="ph:magnifying-glass" />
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
              <Icon name="ph:magnifying-glass" class="size-3.5" />
              Ranked results for “{searchQuery()}”{' '}
              <span class="font-normal normal-case">(bm25 score, lower is better)</span>
            </div>
            <Show when={search.error}>
              <ErrorState error={search.error} onRetry={() => void rerunSearch()} />
            </Show>
            <Show when={search.loading}>
              <div class="flex justify-center py-4 text-muted-foreground">
                <Spinner class="size-5" text="Searching…" />
              </div>
            </Show>
            <Show when={search() && !search.loading}>
              <Show
                when={(search() ?? []).length > 0}
                fallback={<div class="py-3 text-sm text-muted-foreground">No catalog entries matched that query.</div>}
              >
                <div class="flex flex-col divide-y divide-border">
                  <For each={search()}>
                    {(item) => (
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
                        <Button variant="outline" size="xs" onClick={() => void openDetailByName(item.name)}>
                          Details
                        </Button>
                      </div>
                    )}
                  </For>
                </div>
              </Show>
            </Show>
          </div>
        </Show>
      </div>

      <div class="mb-3 flex flex-col gap-2 sm:flex-row sm:items-center">
        <div class="relative flex-1">
          <Icon name="ph:magnifying-glass" class="absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted-foreground" />
          <Input
            placeholder="Search catalog entries (FTS)…"
            class="pl-9"
            value={filterInput()}
            onInput={(event) => onFilterInput(event.currentTarget.value)}
          />
        </div>
        <Select
          value={kind()}
          items={[
            { label: 'All kinds', value: '' },
            { label: 'tool', value: 'tool' },
            { label: 'media', value: 'media' },
          ]}
          onValueChange={setKind}
          class="sm:w-40"
          ariaLabel="Kind"
        />
      </div>

      <Show when={tools.error}>
        <ErrorState error={tools.error} onRetry={() => void refetch()} class="mb-4" />
      </Show>
      <Show when={tools.loading && !tools()}>
        <Spinner class="size-6 text-muted-foreground" text="Loading tools…" />
      </Show>

      <Show when={tools()}>
        <Show
          when={filtered().length > 0}
          fallback={
            <EmptyState
              icon="ph:wrench"
              title={total() === 0 ? 'No tools or media entries' : 'No entries match the filter'}
              description={
                total() === 0
                  ? 'Install a plugin that declares opaque tool/media entries (fal, monid, hirebase, aimlapi…).'
                  : 'Clear the search or change the kind to see all entries.'
              }
              action={
                total() > 0 ? (
                  <Button
                    variant="outline"
                    size="sm"
                    onClick={() => {
                      setFilterInput('');
                      applyFilter('');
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
          <DataTable
            columns={columns}
            data={filtered()}
            rowKey={(tool) => keyOf(tool)}
            actions={(tool) => (
              <>
                <Button variant="outline" size="xs" onClick={() => setPriceTarget(tool)}>
                  <Icon name="ph:currency-dollar" />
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
                    <Icon name="ph:arrow-clockwise" />
                    Reset
                  </Button>
                </Show>
              </>
            )}
          />
          <div class="mt-3 mb-4 flex flex-wrap items-center justify-end gap-4">
            <span class="text-sm whitespace-nowrap text-muted-foreground">
              <span class="text-foreground">
                {pageStart()}-{pageEnd()}
              </span>{' '}
              of <span class="text-foreground">{total()}</span>
            </span>
            <div class="flex items-center gap-1">
              <button
                type="button"
                class="rounded-md border border-border p-2 text-muted-foreground hover:bg-muted disabled:cursor-not-allowed disabled:opacity-40"
                disabled={pageIndex() <= 0}
                aria-label="Previous page"
                onClick={goPrev}
              >
                <Icon name="ph:caret-left" class="size-4" />
              </button>
              <button
                type="button"
                class="rounded-md border border-border p-2 text-muted-foreground hover:bg-muted disabled:cursor-not-allowed disabled:opacity-40"
                disabled={!nextCursor()}
                aria-label="Next page"
                onClick={goNext}
              >
                <Icon name="ph:caret-right" class="size-4" />
              </button>
            </div>
          </div>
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
        <Show when={detail()}>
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
              <Show
                when={tool().input_schema !== undefined}
                fallback={<div class="text-xs text-muted-foreground">Loading schema…</div>}
              >
                <div>
                  <div class="mb-1.5 text-xs font-semibold tracking-wide text-muted-foreground uppercase">
                    Input schema
                  </div>
                  <pre class="custom-scrollbar max-h-64 overflow-auto rounded-lg border border-border bg-card p-3 font-mono text-xs">
                    {prettyJson(tool().input_schema)}
                  </pre>
                </div>
                <Show when={tool().output_schema}>
                  <div>
                    <div class="mb-1.5 text-xs font-semibold tracking-wide text-muted-foreground uppercase">
                      Output schema
                    </div>
                    <pre class="custom-scrollbar max-h-64 overflow-auto rounded-lg border border-border bg-card p-3 font-mono text-xs">
                      {prettyJson(tool().output_schema)}
                    </pre>
                  </div>
                </Show>
              </Show>
            </div>
          )}
        </Show>
      </Dialog>
    </div>
  );
}
