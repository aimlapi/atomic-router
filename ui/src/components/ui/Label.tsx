import type { JSX } from 'solid-js';
import { splitProps } from 'solid-js';
import { cn } from '../../lib/cn';

export function Label(props: JSX.LabelHTMLAttributes<HTMLLabelElement>) {
  const [local, rest] = splitProps(props, ['class', 'children']);
  return (
    <label
      class={cn(
        'text-sm font-medium leading-none text-foreground peer-disabled:cursor-not-allowed peer-disabled:opacity-70',
        local.class,
      )}
      {...rest}
    >
      {local.children}
    </label>
  );
}
