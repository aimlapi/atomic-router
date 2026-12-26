import { Show } from 'solid-js';
import { cn } from '../lib/cn';

/** Port of aimlapi-front common/Spinner.vue (svg spin, optional label). */
export function Spinner(props: { class?: string; text?: string }) {
  const svg = () => (
    <svg
      class={cn('animate-spin', props.class)}
      xmlns="http://www.w3.org/2000/svg"
      fill="none"
      viewBox="0 0 24 24"
      aria-hidden="true"
    >
      <circle class="opacity-25" cx="12" cy="12" r="10" stroke="currentColor" stroke-width="4" />
      <path
        class="opacity-75"
        fill="currentColor"
        d="M4 12a8 8 0 018-8V0C5.373 0 0 5.373 0 12h4zm2 5.291A7.962 7.962 0 014 12H0c0 3.042 1.135 5.824 3 7.938l3-2.647z"
      />
    </svg>
  );
  return (
    <Show when={props.text} fallback={svg()}>
      <div class="flex flex-col items-center justify-center space-y-3">
        {svg()}
        <span class="text-sm">{props.text}</span>
      </div>
    </Show>
  );
}
