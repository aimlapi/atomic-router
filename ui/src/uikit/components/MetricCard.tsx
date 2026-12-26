import { Show } from 'solid-js';
import { FloatingTooltip } from './FloatingTooltip';
import { Icon } from '../lib/icons';

/** Port of aimlapi-front layouts/cabinets/CabinetMetricCard.vue. */
export function MetricCard(props: {
  label: string;
  value: string;
  hint?: string;
  tooltip?: string;
  loading?: boolean;
}) {
  return (
    <div class="flex h-full min-h-[112px] flex-col gap-1 rounded-xl border border-border bg-card p-4">
      <div class="flex h-4 min-w-0 items-center gap-1">
        <span class="truncate text-xs font-medium tracking-wide text-muted-foreground uppercase">{props.label}</span>
        <Show when={props.tooltip}>
          <FloatingTooltip
            placement="bottom"
            trigger={
              <button
                type="button"
                class="inline-flex shrink-0 items-center justify-center rounded-full text-muted-foreground hover:text-foreground"
                aria-label={`Info: ${props.label}`}
              >
                <Icon name="ph:info-bold" class="size-3.5" />
              </button>
            }
          >
            <div class="max-w-[260px] whitespace-pre-line">{props.tooltip}</div>
          </FloatingTooltip>
        </Show>
      </div>
      <Show
        when={!props.loading}
        fallback={<div class="mt-1 h-7 w-24 animate-pulse rounded-md bg-muted" />}
      >
        <span class="truncate text-2xl leading-tight font-bold text-foreground tabular-nums">{props.value}</span>
      </Show>
      <Show when={props.hint}>
        <span class="mt-auto text-xs text-muted-foreground">{props.hint}</span>
      </Show>
    </div>
  );
}
