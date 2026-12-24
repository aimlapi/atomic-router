import type { JSX } from 'solid-js';
import { splitProps } from 'solid-js';
import { cn } from '../../lib/cn';
import { Icon } from './Icon';
import { inputVariants } from './input-variants';

export interface SelectProps extends JSX.SelectHTMLAttributes<HTMLSelectElement> {
  class?: string;
  wrapperClass?: string;
}

export function Select(props: SelectProps) {
  const [local, rest] = splitProps(props, ['class', 'wrapperClass', 'children']);
  return (
    <span class={cn('relative inline-flex w-full', local.wrapperClass)}>
      <select
        class={cn(
          inputVariants(),
          'h-9 appearance-none pr-8 text-sm [&>option]:bg-popover [&>option]:text-popover-foreground',
          local.class,
        )}
        {...rest}
      >
        {local.children}
      </select>
      <Icon
        name="chevron-down"
        class="pointer-events-none absolute top-1/2 right-2.5 size-4 -translate-y-1/2 text-muted-foreground"
      />
    </span>
  );
}
