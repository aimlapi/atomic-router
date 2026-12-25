import { Show, createEffect, createUniqueId, onCleanup, type JSX } from 'solid-js';
import { Portal } from 'solid-js/web';
import { cn } from '../../lib/cn';
import { focusRing } from './button-variants';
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

const FOCUSABLE =
  'a[href], button:not([disabled]), textarea:not([disabled]), input:not([disabled]), select:not([disabled]), [tabindex]:not([tabindex="-1"])';

/** Port of aimlapi-front Dialog/DialogContent: overlay bg-black/50 + bg-background rounded-xl p-6 panel. */
export function Dialog(props: DialogProps) {
  const titleId = createUniqueId();
  const descId = createUniqueId();
  let panel: HTMLDivElement | undefined;

  createEffect(() => {
    if (!props.open) return;
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const focusables = () =>
      Array.from(panel?.querySelectorAll<HTMLElement>(FOCUSABLE) ?? []).filter(
        (el) => el.offsetParent !== null || el === document.activeElement,
      );
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        props.onClose();
        return;
      }
      if (event.key !== 'Tab' || !panel) return;
      const list = focusables();
      if (list.length === 0) {
        event.preventDefault();
        panel.focus();
        return;
      }
      const first = list[0]!;
      const last = list[list.length - 1]!;
      const active = document.activeElement;
      if (event.shiftKey && (active === first || active === panel)) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && active === last) {
        event.preventDefault();
        first.focus();
      }
    };
    document.addEventListener('keydown', onKey);
    const previous = document.body.style.overflow;
    document.body.style.overflow = 'hidden';
    // Move focus into the dialog once the portal content is mounted, and trap Tab inside.
    queueMicrotask(() => {
      const list = focusables();
      (list[0] ?? panel)?.focus();
    });
    onCleanup(() => {
      document.removeEventListener('keydown', onKey);
      document.body.style.overflow = previous;
      opener?.focus();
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
            ref={panel}
            role="dialog"
            aria-modal="true"
            aria-labelledby={props.title ? titleId : undefined}
            aria-describedby={props.description ? descId : undefined}
            tabindex="-1"
            class={cn(
              'animate-dialog-panel relative z-10 flex max-h-[calc(100dvh-2rem)] w-full max-w-lg flex-col overflow-y-auto rounded-xl border border-border bg-background p-6 shadow-2xl outline-none custom-scrollbar',
              props.class,
            )}
          >
            <Show when={props.title || props.description}>
              <div class="mb-4 pr-8">
                <Show when={props.title}>
                  <h2 id={titleId} class="text-xl font-semibold">
                    {props.title}
                  </h2>
                </Show>
                <Show when={props.description}>
                  <div id={descId} class="mt-1 text-sm text-muted-foreground">
                    {props.description}
                  </div>
                </Show>
              </div>
            </Show>
            <Show when={!props.noClose}>
              <button
                type="button"
                onClick={() => props.onClose()}
                aria-label="Close"
                class={cn(
                  'absolute top-4 right-4 flex rounded-md p-0.5 text-muted-foreground transition-colors hover:bg-accent hover:text-foreground',
                  focusRing,
                )}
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
