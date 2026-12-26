import { splitProps, type JSX } from 'solid-js';
import { cva, type VariantProps } from 'class-variance-authority';
import { cn } from '../lib/cn';

// Ported verbatim from aimlapi-front app/components/ui/input-variants.ts.
export const inputVariants = cva(
  'flex w-full rounded-md border border-input bg-background px-3 py-2 text-base text-foreground file:border-0 file:bg-transparent file:text-sm file:font-medium file:text-foreground placeholder:text-muted-foreground outline-none focus:outline-none focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-focus-ring/40 focus-visible:ring-offset-1 focus-visible:ring-offset-background disabled:cursor-not-allowed disabled:opacity-50 md:text-sm',
  {
    variants: {
      size: {
        default: 'h-10',
        sm: 'h-9 px-3 text-sm',
        lg: 'h-11 rounded-xl px-3 text-sm',
      },
    },
    defaultVariants: {
      size: 'default',
    },
  },
);

export type InputVariants = VariantProps<typeof inputVariants>;

export interface InputProps extends Omit<JSX.InputHTMLAttributes<HTMLInputElement>, 'size'> {
  size?: InputVariants['size'];
}

/** Port of aimlapi-front ui/Input.vue (shadcn-style input). */
export function Input(props: InputProps) {
  const [local, rest] = splitProps(props, ['size', 'class']);
  return <input class={cn(inputVariants({ size: local.size }), local.class)} {...rest} />;
}
