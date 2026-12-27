import { Select as KSelect } from '@kobalte/core/select';
import { Show } from 'solid-js';
import { cn } from '../lib/cn';
import { Icon } from '../lib/icons';

export interface SelectOption<T extends string = string> {
  label: string;
  value: T;
  icon?: string;
}

export interface SelectProps<T extends string = string> {
  items: readonly SelectOption<T>[];
  value: T;
  onValueChange: (value: T) => void;
  position?: 'top' | 'bottom';
  disabled?: boolean;
  optionsMaxHeight?: string;
  placeholder?: string;
  class?: string;
  ariaLabel?: string;
}

/** Port of aimlapi-front kit/inputs/Select.vue on Kobalte Select (Listbox markup). */
export function Select<T extends string>(props: SelectProps<T>) {
  const selected = () => props.items.find((item) => item.value === props.value) ?? null;
  return (
    <div class={cn('relative w-full min-w-0', props.class)}>
      <KSelect<SelectOption<T>>
        options={props.items as SelectOption<T>[]}
        value={selected()}
        optionValue="value"
        optionTextValue="label"
        placeholder={props.placeholder}
        disabled={props.disabled}
        onChange={(option) => {
          if (option) props.onValueChange(option.value);
        }}
        sameWidth
        gutter={4}
        placement={props.position === 'bottom' ? 'bottom' : 'top'}
        itemComponent={(itemProps) => {
          const item = () => itemProps.item.rawValue as SelectOption<T>;
          return (
            <KSelect.Item
              item={itemProps.item}
              class="mx-1 flex cursor-default items-center gap-2 rounded-sm px-3 py-2 text-sm text-popover-foreground focus:outline-none data-[highlighted]:bg-accent data-[highlighted]:text-accent-foreground data-[selected]:bg-muted data-[selected]:font-semibold data-[selected]:text-foreground"
            >
              <Show when={item().icon}>
                <span class="shrink-0">{item().icon}</span>
              </Show>
              <span class="block truncate">{item().label}</span>
            </KSelect.Item>
          );
        }}
      >
        <KSelect.Trigger
          aria-label={props.ariaLabel}
          class="flex h-10 w-full items-center justify-between gap-2 rounded-lg border border-border bg-card px-3 py-2 text-left text-sm font-medium text-foreground shadow-sm transition-colors focus:outline-none focus:ring-2 focus:ring-focus-ring/40 focus:ring-offset-1 focus:ring-offset-background data-[expanded]:ring-2 disabled:cursor-not-allowed disabled:bg-muted disabled:text-muted-foreground"
        >
          <span class="flex min-w-0 flex-1 items-center gap-2 truncate">
            <Show when={selected()?.icon}>
              <span class="mt-0.5 shrink-0">{selected()!.icon}</span>
            </Show>
            <span class="truncate">{selected()?.label ?? props.placeholder ?? ''}</span>
          </span>
          <KSelect.Icon as="span" class="contents">
            <Icon
              name="lucide:chevron-down"
              class="size-4 shrink-0 text-muted-foreground opacity-70 transition-transform data-[expanded]:rotate-180"
            />
          </KSelect.Icon>
        </KSelect.Trigger>
        <KSelect.Portal>
          <KSelect.Content
            class="kit-select-dropdown z-[10100] flex flex-col overflow-y-auto rounded-lg border border-border bg-popover py-1 text-popover-foreground shadow-lg outline-none"
            style={{
              width: 'var(--kb-popper-anchor-width)',
              'max-height': props.optionsMaxHeight ?? '12rem',
            }}
          >
            <KSelect.Listbox />
          </KSelect.Content>
        </KSelect.Portal>
      </KSelect>
    </div>
  );
}
