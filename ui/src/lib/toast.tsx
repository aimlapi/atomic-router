import { For, Show, createSignal } from 'solid-js';
import { Portal } from 'solid-js/web';
import { Icon } from '../components/ui/Icon';
import { cn } from './cn';

export type ToastType = 'success' | 'error' | 'info';

interface ToastItem {
  id: number;
  type: ToastType;
  message: string;
}

const [toasts, setToasts] = createSignal<ToastItem[]>([]);
let nextId = 1;

const META: Record<ToastType, { title: string; icon: string; shell: string; iconBox: string }> = {
  success: { title: 'Success', icon: 'check', shell: 'border-success/50', iconBox: 'bg-success/15 text-success' },
  error: { title: 'Error', icon: 'alert', shell: 'border-destructive/50', iconBox: 'bg-destructive/15 text-destructive' },
  info: { title: 'Info', icon: 'info', shell: 'border-brand/50', iconBox: 'bg-brand/15 text-brand' },
};

export function removeToast(id: number) {
  setToasts((items) => items.filter((item) => item.id !== id));
}

export function pushToast(type: ToastType, message: string) {
  const id = nextId++;
  setToasts((items) => [...items.slice(-3), { id, type, message }]);
  window.setTimeout(() => removeToast(id), type === 'error' ? 7000 : 4000);
}

export const toast = {
  success: (message: string) => pushToast('success', message),
  error: (message: string) => pushToast('error', message),
  info: (message: string) => pushToast('info', message),
};

export function ToastViewport() {
  return (
    <Portal>
      <div class="pointer-events-none fixed top-4 right-4 z-[200000] flex flex-col gap-2">
        <For each={toasts()}>
          {(item) => {
            const meta = META[item.type];
            return (
              <div
                role="alert"
                class={cn(
                  'animate-toast-in pointer-events-auto flex w-max min-w-[280px] max-w-[calc(100vw-2rem)] cursor-pointer items-center gap-3 rounded-lg border bg-card py-3 pl-3 pr-2 shadow-lg',
                  meta.shell,
                )}
                onClick={() => removeToast(item.id)}
              >
                <div class={cn('inline-flex size-8 shrink-0 items-center justify-center rounded-lg', meta.iconBox)}>
                  <Icon name={meta.icon} class="size-5" />
                  <span class="sr-only">{meta.title}</span>
                </div>
                <div class="flex min-w-0 flex-1 flex-col gap-0.5 pr-1">
                  <span class="text-sm font-semibold text-foreground">{meta.title}</span>
                  <span class="break-words text-xs text-muted-foreground">{item.message}</span>
                </div>
                <button
                  type="button"
                  class="inline-flex size-8 shrink-0 items-center justify-center rounded-lg text-muted-foreground transition-colors hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-focus-ring/40"
                  aria-label="Close"
                  onClick={(event) => {
                    event.stopPropagation();
                    removeToast(item.id);
                  }}
                >
                  <Icon name="x" class="size-4" />
                </button>
              </div>
            );
          }}
        </For>
      </div>
    </Portal>
  );
}

export function ToastHint(props: { show: boolean }) {
  return (
    <Show when={props.show}>
      <span />
    </Show>
  );
}
