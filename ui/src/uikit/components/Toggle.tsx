import { tv } from 'tailwind-variants';
import { cn } from '../lib/cn';

// Ported from aimlapi-front kit/inputs/Toggle.vue (table switch).
const styles = tv({
  slots: {
    button:
      'relative inline-flex shrink-0 cursor-pointer items-center rounded-full border-2 border-transparent bg-input transition-colors outline-none focus-visible:ring-2 focus-visible:ring-focus-ring/45 focus-visible:ring-offset-1 focus-visible:ring-offset-background disabled:cursor-not-allowed disabled:opacity-50',
    handle:
      'pointer-events-none inline-block rounded-full bg-background shadow-lg ring-0 transition-transform size-5',
  },
  variants: {
    color: {
      primary: {},
      black: {},
      green: {},
    },
    checked: {
      true: { handle: 'translate-x-5' },
      false: { handle: 'translate-x-0' },
    },
  },
  defaultVariants: { color: 'primary' },
});

export function Toggle(props: {
  checked: boolean;
  onCheckedChange: (checked: boolean) => void;
  disabled?: boolean;
  alt?: string;
  color?: 'primary' | 'black' | 'green';
  class?: string;
}) {
  const color = () => props.color ?? 'primary';
  return (
    <button
      type="button"
      role="switch"
      aria-checked={props.checked}
      aria-label={props.alt}
      disabled={props.disabled}
      onClick={() => props.onCheckedChange(!props.checked)}
      class={cn(
        styles().button(),
        'h-6 w-11',
        props.checked && (color() === 'green' ? 'bg-success' : 'bg-primary'),
        props.disabled && 'cursor-not-allowed',
        props.class,
      )}
    >
      <span class="sr-only">{props.alt}</span>
      <span class={styles({ checked: props.checked }).handle()} />
    </button>
  );
}
