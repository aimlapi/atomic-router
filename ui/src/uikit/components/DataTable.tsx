import { A } from '@solidjs/router';
import { For, Show, type JSX } from 'solid-js';
import { cn } from '../lib/cn';
import { formatDate, formatMoney } from '../lib/format';
import { Copy } from './Copy';
import { SkeletonLine } from './Skeleton';

export interface Column<T = any> {
  name: string;
  label: string;
  field?: (item: T) => string | number | null | undefined;
  /** Renders rich JSX in place of field (tables composed on kit primitives). */
  render?: (item: T) => JSX.Element;
  status?: boolean;
  dateFormat?: string;
  money?: boolean;
  token?: boolean;
  link?: (item: T) => string;
  click?: (item: T) => void;
  width?: number;
  classes?: string;
  headerClass?: string;
  align?: 'left' | 'right' | 'center';
}

export interface DataTableProps<T> {
  columns: Column<T>[];
  data: readonly T[];
  rowKey?: (item: T, index: number) => string;
  loading?: boolean;
  shimmerRows?: number;
  nothingText?: string;
  onRowClick?: (item: T) => void;
  actions?: (item: T) => JSX.Element;
  /** Optional tfoot row (e.g. Analytics totals); caller builds the cells. */
  footerRow?: JSX.Element;
  /** Compact cell padding (px-3 py-3) so wide analytics tables fit a 1512px viewport. */
  dense?: boolean;
  class?: string;
}

// Ported from aimlapi-front base/BaseTable.vue with real token classes (the original used
// undefined legacy utilities). Cell modes: status dot, dateFormat, money, token chip, link.
export function DataTable<T = any>(props: DataTableProps<T>) {
  const statusColors: Record<string, string> = { active: '#3984FF', disabled: '#FF3055' };
  const columns = () => props.columns;
  const valueOf = (item: T, column: Column<T>): unknown => {
    if (column.field) return column.field(item);
    return (item as Record<string, unknown>)[column.name] ?? '-';
  };
  const alignClass = (column: Column<T>) =>
    column.align === 'right' ? 'text-right' : column.align === 'center' ? 'text-center' : 'text-left';

  const cellContent = (item: T, column: Column<T>) => {
    if (column.render) return column.render(item);
    const raw = valueOf(item, column);
    const text = String(raw ?? '-');
    if (column.status) {
      const lower = text.toLowerCase();
      return (
        <div class="flex items-center gap-2">
          <div
            class="h-1 w-1 rounded-full"
            style={{ 'background-color': statusColors[lower] ?? 'hsl(var(--muted-foreground))' }}
          />
          <span>{text}</span>
        </div>
      );
    }
    if (column.dateFormat) return <span class="text-muted-foreground">{formatDate(raw as string | number, column.dateFormat)}</span>;
    if (column.money) return <span class="tabular-nums text-muted-foreground">{formatMoney(raw as number)}</span>;
    if (column.token) {
      return (
        <div class="flex max-w-fit items-center gap-1 rounded border border-[#3984FF4D] bg-[#3984FF1A] px-1 py-0.5 text-[#3984FF]">
          <span class="min-w-0 truncate">{text}</span>
          <Copy value={text} class="shrink-0" />
        </div>
      );
    }
    if (column.link) {
      return (
        <A href={column.link(item)} class="text-brand hover:underline">
          {text}
        </A>
      );
    }
    if (column.click) {
      return (
        <button type="button" class="text-left hover:text-brand hover:underline" onClick={() => column.click?.(item)}>
          {text}
        </button>
      );
    }
    return <span class="text-foreground">{text}</span>;
  };

  return (
    <div class={cn('relative overflow-x-auto border-y border-border/50', props.class)}>
      <div class="flex flex-col">
        <div class="overflow-x-auto">
          <div class="inline-block min-w-full align-middle">
            <div class="overflow-hidden">
              <table class="min-w-full">
                <thead class="border-b border-border/50">
                  <tr>
                    <For each={columns()}>
                      {(column) => (
                        <th
                          scope="col"
                          class={cn(
                            'bg-transparent text-xs font-semibold tracking-wider whitespace-nowrap text-muted-foreground uppercase',
                            props.dense ? 'px-2.5 py-3 text-[11px]' : 'px-5 py-4',
                            alignClass(column),
                            column.headerClass,
                          )}
                          style={column.width ? { width: `${column.width}%` } : undefined}
                        >
                          {column.label}
                        </th>
                      )}
                    </For>
                    <Show when={props.actions}>
                      <th class={cn('bg-transparent', props.dense ? 'px-3 py-3' : 'px-5 py-4')} />
                    </Show>
                  </tr>
                </thead>
                <tbody class="divide-y divide-border/50 bg-background">
                  <Show when={props.loading}>
                    <For each={Array.from({ length: props.shimmerRows ?? 5 })}>
                      {() => (
                        <tr>
                          <For each={columns()}>
                            {(column) => (
                              <td
                                class="p-4"
                                style={column.width ? { width: `${column.width}%` } : undefined}
                              >
                                <SkeletonLine class="h-4 w-full" />
                              </td>
                            )}
                          </For>
                          <Show when={props.actions}>
                            <td class="p-4">
                              <SkeletonLine class="h-4 w-full" />
                            </td>
                          </Show>
                        </tr>
                      )}
                    </For>
                  </Show>
                  <Show when={!props.loading && props.data.length === 0}>
                    <tr>
                      <td
                        colspan={columns().length + (props.actions ? 1 : 0)}
                        class="py-4 text-center text-sm text-muted-foreground"
                      >
                        {props.nothingText ?? 'Nothing yet'}
                      </td>
                    </tr>
                  </Show>
                  <Show when={!props.loading && props.data.length > 0}>
                    <For each={props.data}>
                      {(item) => (
                        <tr
                          class={cn(
                            'transition-colors duration-300 hover:bg-muted/50',
                            props.onRowClick && 'cursor-pointer',
                          )}
                          onClick={(event) => {
                            if (!props.onRowClick) return;
                            const target = event.target as HTMLElement;
                            if (target.closest('a,button,input,select,textarea')) return;
                            props.onRowClick?.(item);
                          }}
                        >
                          <For each={columns()}>
                            {(column) => (
                              <td
                                class={cn(
                                  'text-sm whitespace-nowrap',
                                  props.dense ? 'px-2.5 py-3 text-xs' : 'p-4',
                                  alignClass(column),
                                  (column.link || column.click) && 'cursor-pointer',
                                  column.classes,
                                )}
                                style={column.width ? { width: `${column.width}%` } : undefined}
                                onClick={() => {
                                  if (column.click && !column.render) column.click(item);
                                }}
                              >
                                {cellContent(item, column)}
                              </td>
                            )}
                          </For>
                          <Show when={props.actions}>
                            <td class="p-4 text-right whitespace-nowrap" onClick={(event) => event.stopPropagation()}>
                              <div class="flex items-center justify-end gap-1">{props.actions?.(item)}</div>
                            </td>
                          </Show>
                        </tr>
                      )}
                    </For>
                  </Show>
                </tbody>
                <Show when={props.footerRow}>
                  <tfoot class="border-t border-border/50 bg-muted/30">{props.footerRow}</tfoot>
                </Show>
              </table>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}

export { TBody, TD, TH, THead, TR } from './Table';
