import { cn } from '../../lib/cn';

export function Switch(props: {
  checked: boolean;
  onChange: (checked: boolean) => void;
  disabled?: boolean;
  label?: string;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={props.checked}
      aria-label={props.label}
      disabled={props.disabled}
      onClick={() => props.onChange(!props.checked)}
      class={cn(
        'relative inline-flex h-5 w-9 shrink-0 items-center rounded-full border border-transparent transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-focus-ring/45 focus-visible:ring-offset-1 focus-visible:ring-offset-background disabled:cursor-not-allowed disabled:opacity-50',
        props.checked ? 'bg-brand' : 'bg-muted-foreground/30',
      )}
    >
      <span
        class={cn(
          'pointer-events-none block size-4 rounded-full bg-background shadow-sm transition-transform',
          props.checked ? 'translate-x-4' : 'translate-x-0.5',
        )}
      />
    </button>
  );
}
