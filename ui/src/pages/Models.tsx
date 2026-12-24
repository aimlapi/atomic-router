import { For, Show, createMemo, createResource, createSignal } from 'solid-js';
import { PageHeader } from '../components/PageHeader';
import { PriceEditorDialog } from '../components/PriceEditor';
import { Badge } from '../components/ui/Badge';
import { Button } from '../components/ui/Button';
import { Icon } from '../components/ui/Icon';
import { Input } from '../components/ui/Input';
import { Select } from '../components/ui/Select';
import { Spinner } from '../components/ui/Spinner';
import { EmptyState, ErrorState } from '../components/ui/States';
import { Table, TBody, TD, TH, THead, TR } from '../components/ui/Table';
import { adminApi, errorMessage } from '../lib/api';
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

  const keyOf = (model: Model) => `${model.plugin_id}|${model.surface}|${model.declared_name}`;

  const surfaces = createMemo(() => {
    const set = new Set<string>();
    for (const model of models() ?? []) set.add(model.surface);
    return [...set].sort();
  });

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
      toast.error(errorMessage(err));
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
      toast.error(errorMessage(err));
    } finally {
      setBusyKey(null);
    }
  };

  const operatorCount = () => (models() ?? []).filter((m) => m.price_source === 'operator').length;

  return (
    <div>
      <PageHeader
        title="Models"
        description={
          <>
            Catalog rows for standardized surfaces. <span class="font-medium text-foreground">{operatorCount()}</span> of{' '}
            {(models() ?? []).length} rows carry an operator price override.
          </>
        }
        actions={
          <Button variant="outline" size="sm" loading={refreshing()} onClick={refresh}>
            <Icon name="refresh" />
            Refresh
          </Button>
        }
      />

      <div class="mb-4 flex flex-col gap-2 sm:flex-row">
        <div class="relative flex-1">
          <Icon name="search" class="absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted-foreground" />
          <Input
            placeholder="Filter by model, declared name, plugin or surface…"
            class="pl-9"
            value={query()}
            onInput={(event) => setQuery(event.currentTarget.value)}
          />
        </div>
        <Select value={surface()} onChange={(event) => setSurface(event.currentTarget.value)} wrapperClass="sm:w-48">
          <option value="">All surfaces</option>
          <For each={surfaces()}>{(item) => <option value={item}>{item}</option>}</For>
        </Select>
      </div>

      <Show when={models.error}>
        <ErrorState error={models.error} onRetry={() => void refetch()} class="mb-4" />
      </Show>

      <Show when={models.loading && !models()}>
        <Spinner label="Loading models…" />
      </Show>

      <Show when={models()}>
        <Show
          when={filtered().length > 0}
          fallback={
            <EmptyState
              icon="cpu"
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
                <TH>Canonical name</TH>
                <TH>Surface</TH>
                <TH>Plugin / declared</TH>
                <TH>Capabilities</TH>
                <TH>Price</TH>
                <TH class="text-right">Sort price</TH>
                <TH>Refreshed</TH>
                <TH class="text-right">Actions</TH>
              </TR>
            </THead>
            <TBody>
              <For each={filtered()}>
                {(model) => (
                  <TR>
                    <TD>
                      <div class="font-mono text-xs font-medium">{model.name}</div>
                      <Show when={model.declared_name !== model.name}>
                        <div class="mt-0.5 font-mono text-[11px] text-muted-foreground">declared: {model.declared_name}</div>
                      </Show>
                    </TD>
                    <TD>
                      <Badge color={surfaceColor(model.surface)}>{model.surface}</Badge>
                    </TD>
                    <TD class="max-w-[200px]">
                      <div class="truncate text-xs text-muted-foreground" title={model.plugin_id}>
                        {model.plugin_key}
                      </div>
                    </TD>
                    <TD>
                      <div class="flex max-w-[220px] flex-wrap gap-1">
                        <For each={model.capabilities ?? []}>
                          {(capability) => <Badge color="gray">{capability}</Badge>}
                        </For>
                      </div>
                    </TD>
                    <TD class="max-w-[300px]">
                      <div class="text-xs text-foreground">{formatPrice(model.price)}</div>
                      <div class="mt-1 flex items-center gap-1.5">
                        <Badge color={model.price_source === 'operator' ? 'amber' : 'gray'}>{model.price_source}</Badge>
                        <Show when={model.price_source === 'operator'}>
                          <span class="text-[11px] text-muted-foreground">plugin: {formatPrice(model.plugin_price)}</span>
                        </Show>
                      </div>
                    </TD>
                    <TD class="text-right whitespace-nowrap tabular-nums">{formatSortPrice(model.sort_price)}</TD>
                    <TD class="whitespace-nowrap text-xs text-muted-foreground">{formatRelative(model.refreshed_at)}</TD>
                    <TD class="text-right">
                      <div class="flex items-center justify-end gap-1">
                        <Button
                          variant="outline"
                          size="xs"
                          onClick={() => setPriceTarget(model)}
                          title="Set an operator price"
                        >
                          <Icon name="dollar" />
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
        title={`Set price — ${priceTarget()?.name ?? ''}`}
        subtitle={priceTarget() ? `${priceTarget()!.plugin_id} · ${priceTarget()!.surface} · ${priceTarget()!.declared_name}` : ''}
        initial={priceTarget()?.price ?? null}
        pluginPrice={priceTarget()?.plugin_price ?? null}
        onClose={() => setPriceTarget(null)}
        onSave={savePrice}
      />
    </div>
  );
}
