import { For, Show, createMemo, createResource, createSignal } from 'solid-js';
import { DocsLink } from '../components/DocsLink';
import { PageHeader } from '../components/PageHeader';
import { PriceEditorDialog } from '../components/PriceEditor';
import { Badge, Button, DataTable, EmptyState, ErrorState, Icon, Input, Pagination, Select, Spinner, type Column } from '../uikit';
import { adminApi, errorText } from '../lib/api';
import { formatPrice, formatRelative, formatSortPrice, formatUsd } from '../lib/format';
import { surfaceColor } from '../lib/status';
import { toast } from '../lib/toast';
import type { Model, Price } from '../lib/types';

export function Models() {
  const [models, { refetch }] = createResource(async () => (await adminApi.models.list()).items);
  const [query, setQuery] = createSignal('');
  const [surface, setSurface] = createSignal('');
  const [refreshing, setRefreshing] = createSignal(false);
  const [priceTarget, setPriceTarget] = createSignal<Model | null>(null);
  const [busyKey, setBusyKey] = createSignal<string | null>(null);
  // D299: one list call, 100-row page slice in the table state.
  const [page, setPage] = createSignal(1);
  const [limit, setLimit] = createSignal(100);

  const keyOf = (model: Model) => `${model.plugin_id}|${model.surface}|${model.declared_name}`;

  const surfaces = createMemo(() => {
    const set = new Set<string>();
    for (const model of models() ?? []) set.add(model.surface);
    return [...set].sort();
  });
  const surfaceItems = () => [
    { label: 'All surfaces', value: '' },
    ...surfaces().map((item) => ({ label: item, value: item })),
  ];

  const filtered = createMemo(() => {
    const q = query().trim().toLowerCase();
    return (models() ?? []).filter((model) => {
      if (surface() && model.surface !== surface()) return false;
      if (!q) return true;
      return (
        model.name.toLowerCase().includes(q) ||
        model.declared_name.toLowerCase().includes(q) ||
        model.plugin_id.toLowerCase().includes(q) ||
        model.surface.toLowerCase().includes(q)
      );
    });
  });

  const pageCount = createMemo(() => Math.max(1, Math.ceil(filtered().length / limit())));
  const currentPage = createMemo(() => Math.min(page(), pageCount()));
  const paged = createMemo(() => {
    const start = (currentPage() - 1) * limit();
    return filtered().slice(start, start + limit());
  });
  const rangeStart = () => (filtered().length === 0 ? 0 : (currentPage() - 1) * limit() + 1);
  const rangeEnd = () => Math.min(filtered().length, currentPage() * limit());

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
      const updated = await adminApi.models.setPrice(target.plugin_id, target.surface, target.declared_name, price);
      toast.success(`Operator price set for ${updated.name}`);
      setPriceTarget(null);
      await refetch();
    } catch (err) {
      toast.error(errorText(err));
      throw err;
    }
  };

  const resetPrice = async (model: Model) => {
    setBusyKey(keyOf(model));
    try {
      await adminApi.models.resetPrice(model.plugin_id, model.surface, model.declared_name);
      toast.success(`Reset ${model.name} to the plugin price`);
      await refetch();
    } catch (err) {
      toast.error(errorText(err));
    } finally {
      setBusyKey(null);
    }
  };

  const operatorCount = () => (models() ?? []).filter((m) => m.price_source === 'operator').length;

  const columns: Column<Model>[] = [
    {
      name: 'name',
      label: 'Canonical name',
      render: (model) => (
        <>
          <div class="font-mono text-xs font-medium">{model.name}</div>
          <Show when={model.declared_name !== model.name}>
            <div class="mt-0.5 font-mono text-[11px] text-muted-foreground">declared: {model.declared_name}</div>
          </Show>
        </>
      ),
    },
    {
      name: 'surface',
      label: 'Surface',
      render: (model) => <Badge color={surfaceColor(model.surface)}>{model.surface}</Badge>,
    },
    {
      name: 'plugin_key',
      label: 'Plugin / declared',
      render: (model) => (
        <div class="max-w-[200px] truncate text-xs text-muted-foreground" title={model.plugin_id}>
          {model.plugin_key}
        </div>
      ),
    },
    {
      name: 'capabilities',
      label: 'Capabilities',
      render: (model) => (
        <div class="flex max-w-[220px] flex-wrap gap-1">
          <For each={model.capabilities ?? []}>
            {(capability) => <Badge color="gray">{capability}</Badge>}
          </For>
        </div>
      ),
    },
    {
      name: 'price',
      label: 'Price',
      render: (model) => (
        <div class="max-w-[300px]">
          <div class="text-xs text-foreground">{formatPrice(model.price)}</div>
          <div class="mt-1 flex items-center gap-1.5">
            <Badge color={model.price_source === 'operator' ? 'amber' : 'gray'}>{model.price_source}</Badge>
            <Show when={model.price_source === 'operator'}>
              <span class="text-[11px] text-muted-foreground">plugin: {formatPrice(model.plugin_price)}</span>
            </Show>
          </div>
        </div>
      ),
    },
    {
      name: 'sort_price',
      label: 'Sort price',
      align: 'right',
      render: (model) => <span class="tabular-nums">{formatSortPrice(model.sort_price)}</span>,
    },
    {
      name: 'refreshed_at',
      label: 'Refreshed',
      render: (model) => (
        <span class="text-xs text-muted-foreground">{formatRelative(model.refreshed_at)}</span>
      ),
    },
  ];

  return (
    <div>
      <PageHeader
        title="Models"
        description={
          <>
            Catalog rows for standardized surfaces.{' '}
            <span class="font-medium text-foreground">{operatorCount()}</span> of {(models() ?? []).length} rows carry
            an operator price override. <DocsLink to="models">Models &amp; surfaces →</DocsLink>{' '}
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

      <div class="mb-4 flex flex-col gap-2 sm:flex-row">
        <div class="relative flex-1">
          <Icon name="ph:magnifying-glass" class="absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted-foreground" />
          <Input
            placeholder="Filter by model, declared name, plugin or surface…"
            class="pl-9"
            value={query()}
            onInput={(event) => {
              setQuery(event.currentTarget.value);
              setPage(1);
            }}
          />
        </div>
        <Select
          items={surfaceItems()}
          value={surface()}
          onValueChange={(value) => {
            setSurface(value);
            setPage(1);
          }}
          class="sm:w-48"
          ariaLabel="Surface"
        />
      </div>

      <Show when={models.error}>
        <ErrorState error={models.error} onRetry={() => void refetch()} class="mb-4" />
      </Show>

      <Show when={models.loading && !models()}>
        <Spinner class="size-6 text-muted-foreground" text="Loading models…" />
      </Show>

      <Show when={models()}>
        <Show
          when={filtered().length > 0}
          fallback={
            <EmptyState
              icon="ph:cpu"
              title={(models() ?? []).length === 0 ? 'No models in the catalog' : 'No models match the filter'}
              description={
                (models() ?? []).length === 0
                  ? 'Install a provider plugin; its descriptor models are described into the catalog.'
                  : 'Clear the search or surface filter to see every row.'
              }
              action={
                (models() ?? []).length > 0 ? (
                  <Button
                    variant="outline"
                    size="sm"
                    onClick={() => {
                      setQuery('');
                      setSurface('');
                      setPage(1);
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
            data={paged()}
            rowKey={(model) => keyOf(model)}
            actions={(model) => (
              <>
                <Button
                  variant="outline"
                  size="xs"
                  onClick={() => setPriceTarget(model)}
                  title="Set an operator price"
                >
                  <Icon name="ph:currency-dollar" />
                  Price
                </Button>
                <Show when={model.price_source === 'operator'}>
                  <Button
                    variant="ghost"
                    size="xs"
                    loading={busyKey() === keyOf(model)}
                    onClick={() => void resetPrice(model)}
                    title={`Reset to plugin price (${formatUsd(model.sort_price)})`}
                  >
                    <Icon name="ph:arrow-clockwise" />
                    Reset
                  </Button>
                </Show>
              </>
            )}
          />
          <Pagination
            total={filtered().length}
            limit={limit()}
            page={currentPage()}
            totalPages={pageCount()}
            rangeStart={rangeStart()}
            rangeEnd={rangeEnd()}
            onPage={setPage}
            onLimit={(value) => {
              setLimit(value);
              setPage(1);
            }}
          />
        </Show>
      </Show>

      <PriceEditorDialog
        open={priceTarget() !== null}
        title={`Set price — ${priceTarget()?.name ?? ''}`}
        subtitle={
          priceTarget()
            ? `${priceTarget()!.plugin_id} · ${priceTarget()!.surface} · ${priceTarget()!.declared_name}`
            : ''
        }
        initial={priceTarget()?.price ?? null}
        pluginPrice={priceTarget()?.plugin_price ?? null}
        onClose={() => setPriceTarget(null)}
        onSave={savePrice}
      />
    </div>
  );
}
