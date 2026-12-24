import type { JSX } from 'solid-js';
import { Show } from 'solid-js';
import { ApiError } from '../../lib/api';
import { cn } from '../../lib/cn';
import { Icon } from './Icon';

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
        <Icon name={props.icon ?? 'info'} class="size-5" />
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

/** Renders a RouterError envelope `{error:{code,message,details?}}` (or any Error). */
export function ErrorState(props: { error: unknown; class?: string; onRetry?: () => void }) {
  const code = () => (props.error instanceof ApiError ? props.error.code : 'error');
  const message = () =>
    props.error instanceof Error ? props.error.message : String(props.error ?? 'Unknown error');
  const details = () => {
    const error = props.error;
    if (error instanceof ApiError && error.details !== undefined) {
      return JSON.stringify(error.details, null, 2);
    }
    return null;
  };
  return (
    <div
      role="alert"
      class={cn(
        'flex items-start gap-3 rounded-xl border border-destructive/40 bg-destructive/5 px-4 py-3 text-sm',
        props.class,
      )}
    >
      <Icon name="alert" class="mt-0.5 size-4 text-destructive" />
      <div class="min-w-0 flex-1">
        <div class="flex flex-wrap items-center gap-2">
          <span class="font-semibold text-destructive">Request failed</span>
          <code class="rounded bg-destructive/10 px-1.5 py-0.5 text-xs text-destructive">{code()}</code>
        </div>
        <p class="mt-1 break-words text-foreground">{message()}</p>
        <Show when={details()}>
          <pre class="custom-scrollbar mt-2 max-h-48 overflow-auto rounded-md bg-background/60 p-2 text-xs whitespace-pre-wrap">
            {details()}
          </pre>
        </Show>
      </div>
      <Show when={props.onRetry}>
        <button
          type="button"
          class="text-xs font-semibold text-foreground underline underline-offset-4 hover:text-muted-foreground"
          onClick={() => props.onRetry?.()}
        >
          Retry
        </button>
      </Show>
    </div>
  );
}
