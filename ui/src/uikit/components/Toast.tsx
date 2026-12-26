import { For, createSignal } from 'solid-js';
import { Portal } from 'solid-js/web';
import { cn } from '../lib/cn';
import { Icon } from '../lib/icons';

export type ToastType = 'success' | 'error' | 'info';

export interface ToastOptions {
  type?: ToastType;
  message: string;
  timeout?: number;
  onClick?: () => void;
}

interface ToastItem {
  id: number;
  type: ToastType;
  message: string;
  onClick?: () => void;
}

const [toasts, setToasts] = createSignal<ToastItem[]>([]);
let nextId = 1;

function removeToast(id: number) {
  setToasts((items) => items.filter((item) => item.id !== id));
}

const DEFAULT_TIMEOUT_MS = 3000;

export function pushToast(type: ToastType, message: string, options?: { timeout?: number; onClick?: () => void }) {
  const id = nextId++;
  setToasts((items) => [...items.slice(-4), { id, type, message, onClick: options?.onClick }]);
  const ms = options?.timeout === 0 ? 0 : (options?.timeout ?? DEFAULT_TIMEOUT_MS);
  if (ms > 0) window.setTimeout(() => removeToast(id), ms);
}

export const toast = {
  success: (message: string, timeout?: number) => pushToast('success', message, { timeout }),
  error: (message: string, timeout?: number) => pushToast('error', message, { timeout }),
  info: (message: string, timeout?: number) => pushToast('info', message, { timeout }),
  show: (options: ToastOptions) =>
    pushToast(options.type ?? 'info', options.message, { timeout: options.timeout, onClick: options.onClick }),
};

const META: Record<ToastType, { title: string; icon: string; shell: string; iconBox: string }> = {
  success: {
    title: 'Success',
    icon: 'ph:check-bold',
    shell: 'border-success/50',
    iconBox: 'bg-success/15 text-success',
  },
  error: {
    title: 'Error',
    icon: 'ph:warning-bold',
    shell: 'border-destructive/50',
    iconBox: 'bg-destructive/15 text-destructive',
  },
  info: {
    title: 'Info',
    icon: 'ph:info-bold',
    shell: 'border-brand/50',
    iconBox: 'bg-brand/15 text-brand',
  },
};

/** Port of aimlapi-front common/Toast.vue (top-right, kit markup, z-[11000]). */
export function ToastViewport() {
  return (
    <Portal>
      <div class="pointer-events-none fixed top-4 right-4 z-[11000]">
        <div class="relative flex flex-col items-end gap-2">
          <For each={toasts()}>
            {(item, index) => {
              const meta = META[item.type];
              return (
                <div
                  role="alert"
                  class={cn(
                    'animate-toast-in pointer-events-auto flex w-max min-w-[280px] max-w-[calc(100vw-2rem)] cursor-pointer items-center gap-3 rounded-lg border bg-card py-3 pr-2 pl-3 shadow-lg',
                    meta.shell,
                  )}
                  style={{ 'z-index': 1000 + index() }}
                  onClick={() => {
                    item.onClick?.();
                    removeToast(item.id);
                  }}
                >
                  <div class={cn('inline-flex size-8 shrink-0 items-center justify-center rounded-lg', meta.iconBox)}>
                    <Icon class="size-5" name={meta.icon} />
                    <span class="sr-only">{meta.title}</span>
                  </div>
                  <div class="flex min-w-0 flex-1 flex-col gap-0.5 pr-1">
                    <span class="text-sm font-semibold text-foreground">{meta.title}</span>
                    <span class="break-words text-xs text-muted-foreground">{item.message}</span>
                  </div>
                  <button
                    type="button"
                    class="inline-flex size-8 shrink-0 items-center justify-center rounded-lg text-muted-foreground transition-colors hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-focus-ring/40 focus-visible:ring-offset-1 focus-visible:ring-offset-card"
                    onClick={(event) => {
                      event.stopPropagation();
                      removeToast(item.id);
                    }}
                  >
                    <span class="sr-only">Close</span>
                    <Icon name="ph:x" class="size-5" />
                  </button>
                </div>
              );
            }}
          </For>
        </div>
      </div>
    </Portal>
  );
}
