import type { JSX } from 'solid-js';
import { splitProps } from 'solid-js';
import { cn } from '../../lib/cn';
import { Icon } from './Icon';
import { type ButtonVariants, buttonVariants } from './button-variants';

export interface ButtonProps extends JSX.ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: ButtonVariants['variant'];
  size?: ButtonVariants['size'];
  loading?: boolean;
}

export function Button(props: ButtonProps) {
  const [local, rest] = splitProps(props, ['variant', 'size', 'loading', 'class', 'children', 'disabled', 'type']);
  return (
    <button
      type={local.type ?? 'button'}
      disabled={local.disabled || local.loading}
      class={cn(buttonVariants({ variant: local.variant, size: local.size }), local.class)}
      {...rest}
    >
      {local.loading ? <Icon name="loader" class="animate-spin" /> : null}
      {local.children}
    </button>
  );
}
