import { Show, createSignal } from 'solid-js';
import { cn } from '../lib/cn';
import { Icon } from '../lib/icons';
import { toast } from './Toast';

async function writeClipboard(value: string) {
  try {
    await navigator.clipboard.writeText(value);
  } catch {
    const area = document.createElement('textarea');
    area.value = value;
    document.body.appendChild(area);
    area.select();
    document.execCommand('copy');
    area.remove();
  }
}

/** Port of aimlapi-front kit/buttons/Copy.vue (copy → ph:check green + toast). */
export function Copy(props: { value: string; class?: string; label?: string }) {
  const [copied, setCopied] = createSignal(false);
  const copy = () => {
    void writeClipboard(props.value);
    toast.success('Copied to clipboard!', 2000);
    setCopied(true);
    window.setTimeout(() => setCopied(false), 1000);
  };
  return (
    <span class={cn('flex items-center', props.class)}>
      <Show
        when={copied()}
        fallback={
          <button
            type="button"
            onClick={(event) => {
              event.stopPropagation();
              copy();
            }}
            aria-label={props.label ?? 'Copy'}
            title={props.label ?? 'Copy'}
            class="inline-flex items-center justify-center rounded-sm outline-none focus-visible:ring-2 focus-visible:ring-focus-ring/40"
          >
            <Icon
              name="ph:copy"
              class="h-4 w-4 cursor-pointer transition-opacity duration-200 ease-in-out"
            />
          </button>
        }
      >
        <Icon name="ph:check" class="h-4 w-4 text-green-500" />
      </Show>
    </span>
  );
}
