import { Show } from 'solid-js';
import { cn } from '../lib/cn';
import { Icon } from '../lib/icons';

/** Port of aimlapi-front kit/inputs/Checkbox.vue. */
export function Checkbox(props: {
  checked: boolean;
  onChange: (checked: boolean) => void;
  disabled?: boolean;
  color?: 'gray' | 'blue';
  class?: string;
  children?: any;
}) {
  return (
    <label class={cn('relative inline-flex size-4 items-center justify-center rounded border transition-colors', props.checked ? (props.color === 'blue' ? 'border-primary bg-primary' : 'border-foreground bg-foreground') : 'border-border bg-card hover:border-muted-foreground', props.class)}>
      <input
        type="checkbox"
        checked={props.checked}
        disabled={props.disabled}
        class="absolute inset-0 m-0 cursor-pointer opacity-0 disabled:cursor-not-allowed"
        onChange={(event) => props.onChange(event.currentTarget.checked)}
      />
      <Show when={props.checked}>
        <Icon name="ph:check-bold" class="pointer-events-none size-3 text-background" />
      </Show>
    </label>
  );
}
