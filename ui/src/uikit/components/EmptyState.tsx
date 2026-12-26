import type { JSX } from 'solid-js';
import { Show } from 'solid-js';
import { cn } from '../lib/cn';
import { Icon } from '../lib/icons';

/** Composition over kit Card/Icon/Button (no kit EmptyState exists in aimlapi-front). */
export function EmptyState(props: {
  icon?: string;
  title: string;
  description?: string;
  action?: JSX.Element;
  class?: string;
}) {
  return (
    <div
      class={cn(
        'flex flex-col items-center justify-center gap-2 rounded-xl border border-dashed border-border bg-card/50 px-6 py-12 text-center',
        props.class,
      )}
    >
      <div class="flex size-11 items-center justify-center rounded-xl bg-muted text-muted-foreground">
        <Icon name={props.icon ?? 'ph:info'} class="size-5" />
      </div>
      <div class="text-sm font-semibold text-foreground">{props.title}</div>
      <Show when={props.description}>
        <p class="max-w-md text-sm text-muted-foreground">{props.description}</p>
      </Show>
      <Show when={props.action}>
        <div class="mt-2">{props.action}</div>
      </Show>
    </div>
  );
}
