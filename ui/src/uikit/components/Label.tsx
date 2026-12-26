import { splitProps, type JSX } from 'solid-js';
import { cn } from '../lib/cn';

/** Port of aimlapi-front ui/Label.vue. */
export function Label(props: JSX.LabelHTMLAttributes<HTMLLabelElement>) {
  const [local, rest] = splitProps(props, ['class', 'children']);
  return (
    <label class={cn('text-sm font-medium leading-none text-foreground', local.class)} {...rest}>
      {local.children}
    </label>
  );
}
