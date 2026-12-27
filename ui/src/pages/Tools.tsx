import { For, Show, createMemo, createResource, createSignal, onCleanup } from 'solid-js';
import { DocsLink } from '../components/DocsLink';
import { PageHeader } from '../components/PageHeader';
import { PriceEditorDialog } from '../components/PriceEditor';
import { Badge, Button, DataTable, Dialog, EmptyState, ErrorState, Icon, Input, Select, Spinner, type Column } from '../uikit';
import { adminApi, errorText } from '../lib/api';
import { pluginLabel } from '../lib/pluginHelp';
import { formatPrice, formatRelative, formatSortPrice, prettyJson } from '../lib/format';
import { toast } from '../lib/toast';
import type { Price, ToolEntry } from '../lib/types';

const PAGE_SIZE = 100;

export function Tools() {
  // D299/D336: server-side paging (cursor stack), summary rows with lazy schemas,
  // server-side FTS search (paged with a real total) and server-side kind/plugin filters.
  const [query, setQuery] = createSignal('');
  const [filterInput, setFilterInput] = createSignal('');
  const [kind, setKind] = createSignal('');
  const [plugin, setPlugin] = createSignal('');
  const [cursors, setCursors] = createSignal<(string | null)[]>([null]);
  const [pageIndex, setPageIndex] = createSignal(0);
  const [refreshing, setRefreshing] = createSignal(false);

  const [plugins] = createResource(async () => (await adminApi.plugins.list()).items);

  const cursor = createMemo(() => cursors()[pageIndex()] ?? undefined);
  const filters = createMemo(() => ({
    q: query().trim(),
    kind: kind() || undefined,
    plugin: plugin() || undefined,
  }));
  const [tools, { refetch }] = createResource(
    () => ({ cursor: cursor(), ...filters() }),
    async (key) =>
      adminApi.tools.list({
        limit: PAGE_SIZE,
        cursor: key.cursor,
        fields: 'summary',
        q: key.q || undefined,
        kind: key.kind as 'tool' | 'media' | undefined,
        plugin: key.plugin,
      }),
  );
  const [operatorCount] = createResource(
    () => filters(),
    async (key) => {
      try {
        const response = await adminApi.tools.list({
          limit: 1,
          fields: 'summary',
          q: key.q || undefined,
          kind: key.kind as 'tool' | 'media' | undefined,
          plugin: key.plugin,
          priceSource: 'operator',
        });
        return response.total;
      } catch {
        return 0;
      }
    },
  );
  const total = () => tools()?.total ?? 0;
  const nextCursor = () => tools()?.next_cursor ?? null;
  const pageStart = () => (total() === 0 ? 0 : pageIndex() * PAGE_SIZE + 1);
  const pageEnd = () =>
    total() === 0 ? 0 : pageStart() + (tools()?.items.length ?? 1) - 1;

  const resetPaging = () => {
    setPageIndex(0);
    setCursors([null]);
  };
  const applyFilter = (value: string) => {
    setQuery(value);
    resetPaging();
  };

  let filterTimer: ReturnType<typeof setTimeout> | undefined;
  onCleanup(() => {
    if (filterTimer) clearTimeout(filterTimer);
  });
  const onFilterInput = (value: string) => {
    setFilterInput(value);
    if (filterTimer) clearTimeout(filterTimer);
    filterTimer = setTimeout(() => applyFilter(value), 250);
  };
  const changeKind = (value: string) => {
    setKind(value);
    resetPaging();
  };
  const changePlugin = (value: string) => {
    setPlugin(value);
    resetPaging();
  };
  const clearFilters = () => {
    setFilterInput('');
    setQuery('');
    setKind('');
    setPlugin('');
    resetPaging();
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

  const [priceTarget, setPriceTarget] = createSignal<ToolEntry | null>(null);
  const [detailTarget, setDetailTarget] = createSignal<ToolEntry | null>(null);
  const [detailFull, setDetailFull] = createSignal<ToolEntry | null>(null);
  const [busyKey, setBusyKey] = createSignal<string | null>(null);

  const keyOf = (tool: ToolEntry) => `${tool.plugin_id}|${tool.kind}|${tool.local_name}`;

  /** Fetches the full row (with schemas) for one entry by exact `mcp_name` (D336). */
  const loadFullEntry = async (mcpName: string): Promise<ToolEntry | null> => {
    try {
      const response = await adminApi.tools.list({ name: mcpName, limit: 1, fields: 'full' });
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
  const detail = () => detailFull() ?? detailTarget();

  const refresh = async () => {
    setRefreshing(true);
    try {
      await refetch();
    } finally {
      setRefreshing(false);
    }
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

  const pluginOptions = () => [
    { label: 'All plugins', value: '' },
    ...((plugins() ?? []).map((item) => ({ label: pluginLabel(item), value: item.id })) ?? []),
  ];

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
            <span class="font-medium text-foreground">{operatorCount() ?? 0}</span> of{' '}
            <span class="font-medium text-foreground">{total()}</span> matching entries carry an operator price
            override.{' '}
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
        <div class="flex flex-col gap-2 sm:flex-row">
          <div class="relative flex-1">
            <Icon name="ph:magnifying-glass" class="absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted-foreground" />
            <Input
              placeholder="Search tools and media by name or description…"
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
            onValueChange={changeKind}
            class="sm:w-40"
            ariaLabel="Kind"
          />
          <Select
            value={plugin()}
            items={pluginOptions()}
            onValueChange={changePlugin}
            class="sm:w-56"
            ariaLabel="Plugin"
          />
          <Show when={query().trim() || kind() || plugin()}>
            <Button variant="ghost" onClick={clearFilters}>
              Clear filters
            </Button>
          </Show>
        </div>
        <p class="mt-2 text-xs text-muted-foreground">
          Search, kind and plugin filters run on the router across the whole catalog; results are paged server-side
          with the real match count.
        </p>
      </div>

      <Show when={tools.error}>
        <ErrorState error={tools.error} onRetry={() => void refetch()} class="mb-4" />
      </Show>
      <Show when={tools.loading && !tools()}>
        <Spinner class="size-6 text-muted-foreground" text="Loading tools…" />
      </Show>

      <Show when={tools()}>
        <Show
          when={(tools()?.items.length ?? 0) > 0}
          fallback={
            <EmptyState
              icon="ph:wrench"
              title={total() === 0 ? 'No tools or media entries' : 'No entries match the filter'}
              description={
                total() === 0
                  ? 'Install a plugin that declares opaque tool/media entries (fal, monid, hirebase, aimlapi…).'
                  : 'Clear the search or change the kind/plugin filter to see all entries.'
              }
              action={
                query() || kind() || plugin() ? (
                  <Button variant="outline" size="sm" onClick={clearFilters}>
                    Clear filters
                  </Button>
                ) : undefined
              }
            />
          }
        >
          <DataTable
            columns={columns}
            data={tools()?.items ?? []}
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
