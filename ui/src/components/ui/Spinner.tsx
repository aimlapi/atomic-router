import { Show } from 'solid-js';
import { cn } from '../../lib/cn';
import { Icon } from './Icon';

export function Spinner(props: { class?: string; label?: string }) {
  return (
    <div class={cn('flex items-center justify-center gap-2 py-10 text-sm text-muted-foreground', props.class)}>
      <Icon name="loader" class="size-5 animate-spin" />
      <Show when={props.label}>
        <span>{props.label}</span>
      </Show>
    </div>
  );
}
