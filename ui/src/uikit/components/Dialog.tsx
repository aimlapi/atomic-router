import { Show, createEffect, createUniqueId, onCleanup, splitProps, type JSX } from 'solid-js';
import { Portal } from 'solid-js/web';
import { cn } from '../lib/cn';
import { Icon } from '../lib/icons';

const FOCUSABLE =
  'a[href], button:not([disabled]), textarea:not([disabled]), input:not([disabled]), select:not([disabled]), [tabindex]:not([tabindex="-1"])';

export interface DialogShellProps {
  open: boolean;
  onClose: () => void;
  variant?: 'dialog' | 'modal';
  title?: JSX.Element;
  description?: JSX.Element;
  children: JSX.Element;
  footer?: JSX.Element;
  class?: string;
  titleClass?: string;
  /** Hide the corner ×. */
  noClose?: boolean;
  noCross?: boolean;
  persistent?: boolean;
  noTitle?: boolean;
}

/** Kit Dialog (z-[10000], bg-background) / Modal (z-[10000], bg-card border shadow-lg) shell.
 * Layer scale (D276): tooltip 9000 < dialog 10000 < popover/menu/select 10100 < toast 11000. */
export function DialogShell(props: DialogShellProps) {
  const titleId = createUniqueId();
  const descId = createUniqueId();
  let panel: HTMLDivElement | undefined;
  const closeBlocked = () => props.persistent || props.noClose;
  const showClose = () => !props.persistent && !props.noClose && !props.noCross;

  createEffect(() => {
    if (!props.open) return;
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const focusables = () =>
      Array.from(panel?.querySelectorAll<HTMLElement>(FOCUSABLE) ?? []).filter(
        (el) => el.offsetParent !== null || el === document.activeElement,
      );
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        if (!closeBlocked()) props.onClose();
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

  const modal = () => props.variant === 'modal';

  return (
    <Show when={props.open}>
      <Portal>
        <div
          class={cn(
            'fixed inset-0 isolate flex w-screen items-center justify-center overflow-y-auto p-4',
            'z-[10000]',
          )}
          data-modal-root
        >
          <div
            class={cn('animate-dialog-overlay fixed inset-0 bg-black/50', props.persistent && 'backdrop-blur-xs')}
            aria-hidden="true"
            onClick={() => {
              if (!closeBlocked()) props.onClose();
            }}
          />
          <div class="pointer-events-none fixed inset-0 z-10 flex min-h-full w-full items-center justify-center px-4">
            <div
              ref={panel}
              role="dialog"
              aria-modal="true"
              aria-labelledby={props.title && !props.noTitle ? titleId : undefined}
              aria-describedby={props.description ? descId : undefined}
              tabindex="-1"
              class={cn(
                'animate-dialog-panel pointer-events-auto relative z-10 flex max-h-[calc(100dvh-2rem)] min-h-0 w-full flex-col overflow-hidden outline-none',
                modal()
                  ? 'rounded-xl border border-border bg-card p-6 shadow-lg'
                  : 'rounded-xl bg-background p-6',
                props.class ?? 'max-w-lg',
              )}
            >
              <Show when={!props.noTitle && props.title}>
                <div class={cn('mb-4 pr-8', props.titleClass)}>
                  <h2 id={titleId} class="text-xl font-semibold">
                    {props.title}
                  </h2>
                  <Show when={props.description}>
                    <div id={descId} class="mt-1 text-sm text-muted-foreground">
                      {props.description}
                    </div>
                  </Show>
                </div>
              </Show>
              <Show when={props.noTitle && props.description}>
                <div id={descId} class="mb-4 pr-8 text-sm text-muted-foreground">
                  {props.description}
                </div>
              </Show>
              <Show when={showClose()}>
                <button
                  type="button"
                  onClick={() => props.onClose()}
                  aria-label="Close"
                  class="absolute top-4 right-4 flex rounded-md outline-none focus-visible:ring-2 focus-visible:ring-focus-ring/40 focus-visible:ring-offset-1 focus-visible:ring-offset-background"
                >
                  <Icon name="ph:x-bold" class="size-6 text-muted-foreground" />
                </button>
              </Show>
              <div class="flex min-h-0 flex-1 flex-col overflow-y-auto custom-scrollbar">{props.children}</div>
              <Show when={props.footer}>
                <div class="mt-6 flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">{props.footer}</div>
              </Show>
            </div>
          </div>
        </div>
      </Portal>
    </Show>
  );
}

export type DialogProps = Omit<DialogShellProps, 'variant'>;

/** Port of aimlapi-front ui/Dialog + DialogContent. */
export function Dialog(props: DialogProps) {
  const [local] = splitProps(props, ['open']);
  return <DialogShell {...props} variant="dialog" open={local.open} />;
}

export function DialogFooter(props: { class?: string; children: JSX.Element }) {
  return (
    <div class={cn('mt-6 flex flex-col-reverse gap-2 sm:flex-row sm:justify-end', props.class)}>
      {props.children}
    </div>
  );
}
