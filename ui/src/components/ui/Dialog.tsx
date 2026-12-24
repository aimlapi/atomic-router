import { Show, createEffect, onCleanup, type JSX } from 'solid-js';
import { Portal } from 'solid-js/web';
import { cn } from '../../lib/cn';
import { Icon } from './Icon';

export interface DialogProps {
  open: boolean;
  onClose: () => void;
  title?: JSX.Element;
  description?: JSX.Element;
  children: JSX.Element;
  footer?: JSX.Element;
  class?: string;
  /** Hide the corner × (e.g. destructive confirm whose footer has Cancel). */
  noClose?: boolean;
}

/** Port of aimlapi-front Dialog/DialogContent: overlay bg-black/50 + bg-background rounded-xl p-6 panel. */
export function Dialog(props: DialogProps) {
  createEffect(() => {
    if (!props.open) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') props.onClose();
    };
    document.addEventListener('keydown', onKey);
    const previous = document.body.style.overflow;
    document.body.style.overflow = 'hidden';
    onCleanup(() => {
      document.removeEventListener('keydown', onKey);
      document.body.style.overflow = previous;
    });
  });

  return (
    <Show when={props.open}>
      <Portal>
        <div class="fixed inset-0 z-[100000] isolate flex w-screen items-center justify-center overflow-y-auto p-4">
          <div
            class="animate-dialog-overlay fixed inset-0 bg-black/50"
            aria-hidden="true"
            onClick={() => props.onClose()}
          />
          <div
            role="dialog"
            aria-modal="true"
            class={cn(
              'animate-dialog-panel relative z-10 flex max-h-[calc(100dvh-2rem)] w-full max-w-lg flex-col overflow-y-auto rounded-xl border border-border bg-background p-6 shadow-2xl custom-scrollbar',
              props.class,
            )}
          >
            <Show when={props.title || props.description}>
              <div class="mb-4 pr-8">
                <Show when={props.title}>
                  <h2 class="text-xl font-semibold">{props.title}</h2>
                </Show>
                <Show when={props.description}>
                  <div class="mt-1 text-sm text-muted-foreground">{props.description}</div>
                </Show>
              </div>
            </Show>
            <Show when={!props.noClose}>
              <button
                type="button"
                onClick={() => props.onClose()}
                aria-label="Close"
                class="absolute top-4 right-4 flex rounded-md p-0.5 text-muted-foreground outline-none transition-colors hover:bg-accent hover:text-foreground focus-visible:ring-2 focus-visible:ring-focus-ring/40"
              >
                <Icon name="x" class="size-5" />
              </button>
            </Show>
            <div class="flex min-h-0 flex-1 flex-col">{props.children}</div>
            <Show when={props.footer}>
              <div class="mt-6 flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">{props.footer}</div>
            </Show>
          </div>
        </div>
      </Portal>
    </Show>
  );
}

export function DialogFooter(props: { class?: string; children: JSX.Element }) {
  return <div class={cn('mt-6 flex flex-col-reverse gap-2 sm:flex-row sm:justify-end', props.class)}>{props.children}</div>;
}
