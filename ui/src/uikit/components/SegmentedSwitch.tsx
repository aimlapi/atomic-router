import { For } from 'solid-js';
import { tv, type VariantProps } from 'tailwind-variants';
import { cn } from '../lib/cn';

// Ported from aimlapi-front kit/inputs/Switch.vue (+ SwitchItem); Solid API takes `items`.
const styles = tv({
  slots: {
    root: 'relative z-0 flex h-10 w-min overflow-hidden rounded-xl border border-border bg-muted p-0.5',
    items: 'z-20 flex',
    label: 'h-full rounded-[10px] border border-border bg-card shadow-sm transition-transform',
    item: 'h-full w-full rounded-lg px-2 whitespace-nowrap transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-focus-ring/40',
  },
  variants: {
    size: {
      sm: {
        items: '*:w-20 text-sm',
        label: 'w-20 min-w-20 text-sm',
      },
      param: {
        root: 'h-8! rounded-lg',
        items: '*:min-w-12 *:px-2.5 text-[13px] leading-snug font-medium whitespace-nowrap',
        label: 'rounded-md',
      },
      md: {
        items: '*:w-28',
        label: 'w-28 min-w-28',
      },
      full: {
        items: 'grid w-full',
      },
    },
  },
  defaultVariants: { size: 'md' },
});

export interface SegmentedSwitchItem {
  value: string;
  label: string;
}

export function SegmentedSwitch(props: {
  items: readonly SegmentedSwitchItem[];
  value: string;
  onValueChange: (value: string) => void;
  size?: NonNullable<VariantProps<typeof styles>['size']>;
  class?: string;
}) {
  const theme = () => styles({ size: props.size ?? 'md' });
  const activeIndex = () => Math.max(0, props.items.findIndex((item) => item.value === props.value));
  return (
    <div class={cn(theme().root(), props.class)}>
      <label class="absolute inset-0 z-10 p-0.5">
        <div
          class={theme().label()}
          style={{
            width: `calc(100% / ${props.items.length || 1})`,
            transform: `translateX(${activeIndex() * 100}%)`,
          }}
        />
      </label>
      <ul
        class={theme().items()}
        style={{ 'grid-template-columns': `repeat(${props.items.length || 1}, 1fr)` }}
      >
        <For each={props.items}>
          {(item) => (
            <li>
              <button
                type="button"
                class={cn(
                  theme().item(),
                  item.value === props.value
                    ? 'font-medium text-foreground'
                    : 'text-muted-foreground hover:text-foreground',
                )}
                aria-pressed={item.value === props.value}
                onClick={() => props.onValueChange(item.value)}
              >
                {item.label}
              </button>
            </li>
          )}
        </For>
      </ul>
    </div>
  );
}
