import { Show } from 'solid-js';
import { cn } from '../lib/cn';
import { Icon } from '../lib/icons';
import { Button } from './Button';

function errCode(error: unknown): string {
  if (error && typeof error === 'object' && 'code' in error) {
    const code = (error as { code?: unknown }).code;
    if (typeof code === 'string') return code;
  }
  return 'error';
}
function errMessage(error: unknown): string {
  if (error instanceof Error) return error.message;
  if (error && typeof error === 'object' && 'message' in error) {
    const message = (error as { message?: unknown }).message;
    if (typeof message === 'string') return message;
  }
  return String(error ?? 'Unknown error');
}
function errDetails(error: unknown): string | null {
  if (error && typeof error === 'object' && 'details' in error) {
    const details = (error as { details?: unknown }).details;
    if (details !== undefined) {
      try {
        return JSON.stringify(details, null, 2);
      } catch {
        return String(details);
      }
    }
  }
  return null;
}

/** Composition over kit Card/Icon/Button (no kit ErrorState exists in aimlapi-front). */
export function ErrorState(props: { error: unknown; class?: string; onRetry?: () => void }) {
  const details = () => errDetails(props.error);
  return (
    <div
      role="alert"
      class={cn(
        'flex items-start gap-3 rounded-xl border border-destructive/40 bg-destructive/5 px-4 py-3 text-sm',
        props.class,
      )}
    >
      <Icon name="ph:warning" class="mt-0.5 size-4 text-destructive" />
      <div class="min-w-0 flex-1">
        <div class="flex flex-wrap items-center gap-2">
          <span class="font-semibold text-destructive">Request failed</span>
          <code class="rounded bg-destructive/10 px-1.5 py-0.5 text-xs text-destructive">{errCode(props.error)}</code>
        </div>
        <p class="mt-1 break-words text-foreground">{errMessage(props.error)}</p>
        <Show when={details()}>
          <pre class="custom-scrollbar mt-2 max-h-48 overflow-auto rounded-md bg-background/60 p-2 text-xs whitespace-pre-wrap">
            {details()}
          </pre>
        </Show>
      </div>
      <Show when={props.onRetry}>
        <Button
          variant="outline"
          size="xs"
          onClick={() => props.onRetry?.()}
        >
          <Icon name="ph:arrow-clockwise" />
          Retry
        </Button>
      </Show>
    </div>
  );
}
