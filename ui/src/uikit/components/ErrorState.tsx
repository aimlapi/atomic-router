import { Show } from 'solid-js';
import { cn } from '../lib/cn';
import { Icon } from '../lib/icons';
import { Button } from './Button';
import { Copy } from './Copy';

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
function rawDetails(error: unknown): unknown {
  if (error && typeof error === 'object' && 'details' in error) {
    return (error as { details?: unknown }).details;
  }
  return undefined;
}
function detailString(error: unknown, key: 'hint' | 'example' | 'docs'): string | null {
  const details = rawDetails(error);
  if (!details || typeof details !== 'object') return null;
  const value = (details as Record<string, unknown>)[key];
  return typeof value === 'string' && value.trim() ? value : null;
}
function safeDocsUrl(value: string): string | null {
  try {
    const parsed = new URL(value);
    return parsed.protocol === 'https:' ? parsed.href : null;
  } catch {
    return null;
  }
}
function errDetails(error: unknown): string | null {
  const details = rawDetails(error);
  if (details === undefined) return null;
  try {
    return JSON.stringify(details, null, 2);
  } catch {
    return String(details);
  }
}

/** Composition over kit Card/Icon/Button (no kit ErrorState exists in aimlapi-front).
 * Renders the actionable envelope (D264): message, `details.hint`, `details.example` with
 * copy, `details.docs` link, and the raw details behind a disclosure. */
export function ErrorState(props: { error: unknown; class?: string; onRetry?: () => void }) {
  const details = () => errDetails(props.error);
  const hint = () => detailString(props.error, 'hint');
  const example = () => detailString(props.error, 'example');
  const docs = () => {
    const value = detailString(props.error, 'docs');
    return value ? safeDocsUrl(value) : null;
  };
  return (
    <div
      role="alert"
      class={cn(
        'flex items-start gap-3 rounded-xl border border-destructive/40 bg-destructive/5 px-4 py-3 text-sm',
        props.class,
      )}
    >
      <Icon name="ph:warning" class="mt-0.5 size-4 shrink-0 text-destructive" />
      <div class="min-w-0 flex-1">
        <div class="flex flex-wrap items-center gap-2">
          <span class="font-semibold text-destructive">Request failed</span>
          <code class="rounded bg-destructive/10 px-1.5 py-0.5 text-xs text-destructive">{errCode(props.error)}</code>
        </div>
        <p class="mt-1 break-words text-foreground">{errMessage(props.error)}</p>
        <Show when={hint()}>
          {(value) => (
            <p class="mt-1.5 flex items-start gap-1.5 break-words text-xs text-muted-foreground">
              <Icon name="ph:info" class="mt-0.5 size-3.5 shrink-0 text-brand" />
              <span>{value()}</span>
            </p>
          )}
        </Show>
        <Show when={example()}>
          {(value) => (
            <div class="mt-2 flex items-start gap-2 rounded-md border border-border bg-background/70 p-2">
              <div class="min-w-0 flex-1">
                <div class="text-[11px] font-medium tracking-wide text-muted-foreground uppercase">Example</div>
                <code class="mt-0.5 block break-all font-mono text-xs text-foreground">{value()}</code>
              </div>
              <Copy value={value()} label="Copy example" />
            </div>
          )}
        </Show>
        <Show when={docs()}>
          {(value) => (
            <a
              href={value()}
              target="_blank"
              rel="noreferrer noopener"
              class="mt-2 inline-flex items-center gap-1 text-xs font-medium text-brand hover:underline"
            >
              Read the docs
              <Icon name="ph:arrow-square-out" class="size-3 shrink-0" />
              <span class="sr-only"> (opens docs in a new tab)</span>
            </a>
          )}
        </Show>
        <Show when={details()}>
          {(value) => (
            <details class="mt-2">
              <summary class="cursor-pointer text-xs text-muted-foreground select-none">Details</summary>
              <pre class="custom-scrollbar mt-1.5 max-h-48 overflow-auto rounded-md bg-background/60 p-2 text-xs whitespace-pre-wrap">
                {value()}
              </pre>
            </details>
          )}
        </Show>
      </div>
      <Show when={props.onRetry}>
        <Button variant="outline" size="xs" onClick={() => props.onRetry?.()}>
          <Icon name="ph:arrow-clockwise" />
          Retry
        </Button>
      </Show>
    </div>
  );
}
